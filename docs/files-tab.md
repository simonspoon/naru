# Files tab (project file browser + editor)

The **Files** tab on a project page (web UI, `#/projects/:id/files`) browses
the file tree of the project's `local_path`, reads individual file contents,
and (task 327) can edit and save a text file's content back to disk —
`local_path`-anchored like the Git tab (touches the store only to read
`local_path`, no CLI: an agent in a terminal edits files directly). Browsing
(the tree, reading content) stays read-only; there are exactly **four** writes —
overwriting an existing text file's full content, creating one new empty file
from the tree (task 672), and renaming or deleting one tree entry, file or
folder (task 877). **Moving** an entry is still a non-goal, and so is creating a
*folder*: the new-project picker's `POST /api/fs/dirs` remains the only folder
create, on its own stricter gate (`docs/fs-browse.md`).

- `pub fn safe_path(root: &str, rel: &str) -> Option<PathBuf>`
  (`src/core/files.rs`) is the sole traversal-defense chokepoint: canonicalizes
  both `root` and `root.join(rel)` (resolving `.`/`..` **and** symlinks) and
  requires the result to be `root` itself or a descendant — rejects
  `../` traversal, absolute-path smuggling, symlink escapes, and nonexistent
  paths in one check. `read_file`, `read_file_download`, `write_file`,
  `tree_level`, `create_file` and `resolve_entry` (the shared front half of
  `rename_path`/`delete_path`) are its only callers — and the last two are the
  ones that resolve something other than the request path itself: they resolve
  the target's **parent**, for reasons each of their sections below spells out.
- `pub fn tree_level(root: &str, rel: &str) -> Option<(Vec<FileTreeEntry>, bool)>`
  (mesa task 410) lists ONE directory level — `root` itself when `rel` is
  `""`, else the subdirectory `rel` resolves to underneath `root`, resolved
  via [`safe_path`] exactly like `read_file`/`write_file` (`None` for
  traversal, absolute-path smuggling, a nonexistent path, or a `rel` that
  resolves to a file). Excludes `EXCLUDED_DIRS` (`.git`, `node_modules`,
  `target`, `dist`, `build`, `.venv`, `venv`, `__pycache__`, `.next`,
  `vendor`, `.cache`) by name, sorting directories before files. Caps at
  `MAX_TREE_ENTRIES` (2,000 entries) — now a **per-directory** cap, not a
  whole-tree one, since a call only ever lists one level; the client re-calls
  this per directory on expand to go deeper. A single flat directory with
  more than 2,000 entries is still capped — laziness alone doesn't solve
  that, it only moves the cap from the whole tree to one folder at a time.
  Symlinks are listed as file leaves and never followed (one rule covers both
  escape and cycle risk). Replaces the old whole-tree recursive `tree_of`/
  `walk_dir` (and the `MAX_TREE_DEPTH` cap that bounded its recursion) —
  depth is now driven entirely by which directories the client has expanded,
  not by a server-side limit.
- `pub fn read_file(root: &str, rel: &str) -> Option<FileContentView>`
  resolves `rel` via `safe_path`, rejects directories, detects binaries via an
  extension allowlist or a NUL-byte sniff (`content: ""` for those), else
  sends a file of at most `FILE_EDIT_CAP` (5 MiB) whole, lossy UTF-8,
  `truncated: false`; a bigger one is its first `FILE_CONTENT_CAP` (256 KiB,
  mirrors the Git tab's `DIFF_CAP`) bytes with the same char-boundary
  truncation as `git.rs::capped`, `truncated: true`. Every view carries
  `edit_limit` (`FILE_EDIT_CAP` in bytes). See "Large files" below.
  `not_utf8` (naru task 2804) is true iff a whole-sent file's bytes are not
  valid UTF-8 (e.g. Latin-1): `content` is a lossy decode, so the pane shows
  it read-only under a "Not UTF-8" notice and `write_file` refuses it.
  `language` is an extension→tag lookup (e.g. `rs`→`rust`) set in both
  branches — it describes the file, not the content. `.xml` and .NET's
  `.csproj`/`.xaml` — XML documents wearing a bespoke extension — all tag as
  `xml` (task 823), which `prismGrammar` resolves onto the already-registered
  `markup` grammar, so this costs no new grammar in the bundle.
- `pub fn read_file_download(root: &str, rel: &str) -> Result<(String,
  Vec<u8>), DownloadFileError>` (task 683) returns `(basename, full bytes)` —
  the file, not a view of it. It resolves `rel` through the same `safe_path`
  and rejects a directory the same way, but shares nothing else with
  `read_file`: no `FILE_CONTENT_CAP`, no binary sniff, no lossy UTF-8. It
  stats first (`fs::metadata().len()`) and returns `TooLarge` for anything
  over `FILE_DOWNLOAD_CAP` (100 MiB) rather than reading it; every other
  failure — `safe_path` rejecting `rel`, a directory, any `fs` error —
  collapses to `NotFound`, `write_file`'s precedent. The cap exists because
  the crate has no streaming-body dependency (no `tokio-util`), so the
  response is built from a `Vec<u8>` held whole in memory; adding a
  dependency to stream instead is a separate decision. The basename is the
  **resolved** path's final component (never a directory prefix out of
  `rel`), falling back to `rel` only when there is none. `read_file` and
  `FILE_CONTENT_CAP` are untouched by this path.
- `pub fn write_file(root: &str, rel: &str, content: &str) -> Result<(),
  WriteFileError>` (task 327) reuses `read_file` to resolve `rel` and check
  editability before writing a byte, then re-resolves via `safe_path` for the
  actual `fs::write` — never a second path-resolution rule. Rejects (as
  `WriteFileError::Validation(reason)`, never writing anything): a binary
  target, a target whose `read_file` view was itself `truncated` (its true
  on-disk size exceeds `FILE_EDIT_CAP`, so the capped view the pane
  showed wasn't the whole file — saving it back would silently truncate it),
  a target whose view is `not_utf8` (saving the lossy decode back would
  replace the real bytes with U+FFFD — the check is the server's, not only
  the pane's), or new `content` that itself exceeds `FILE_EDIT_CAP`. Everything
  `read_file` itself collapses to `None` (traversal, absolute path,
  unlisted/nonexistent path, a directory) — plus an `fs::write` I/O failure —
  collapses the same way here, to `WriteFileError::NotFound`.
- `pub fn create_file(root: &str, rel: &str) -> Result<(), CreateFileError>`
  (task 672) creates ONE empty file at `rel` — the only write in the module
  that brings a new path into existence.

  **It resolves the PARENT through `safe_path`, never the new file itself,**
  and that is the whole design: `safe_path` canonicalizes its candidate, so a
  path that does not exist yet always errors out to `None` — the target could
  never be resolved through it. Relaxing `safe_path` to tolerate a
  nonexistent path was the alternative and is not available: that rejection
  is exactly what `read_file`/`write_file`/`tree_level` rely on. So `rel` is
  split on its last `/` into `(parent_rel, name)` (an empty `parent_rel`
  meaning the project root, anchored as `"."`), the parent is resolved with
  `safe_path` and required to be a directory, and the final component is held
  inside it by the SAME single-component rules `create_dir` applies — trim,
  no empty, not `.`/`..`, no `/`, `\` or NUL — which is what makes
  `parent.join(name)` provably stay inside `parent`. One chokepoint, one
  containment rule, no second path-resolution model.

  An existing target is `Conflict`, tested with `symlink_metadata()` rather
  than `exists()` (a dangling symlink is a name taken — `create_dir`'s rule).
  The file is created with `fs::write(target, "")` — always EMPTY, never
  `create_dir_all`, never a caller-supplied body: content arrives afterwards
  through `write_file`, so there is no second content cap, binary sniff or
  truncation rule to keep in sync. An I/O failure is `NotFound`,
  `AlreadyExists` is `Conflict`, mirroring `create_dir`.
- `GET /api/projects/{id}/files[?path=<rel>]` → `ProjectFileTree` via
  `files::tree_level` — one directory level per call (mesa task 410). `path`
  omitted lists `local_path` itself (the root level); `path` given lists that
  subdirectory instead. The three-rung empty-state ladder (no `local_path` →
  `{path: null, tree: null}`; dead/unreadable folder → `{path, tree: null}`;
  live folder → `{path, tree: Some(entries), truncated}`, never an error)
  applies only to the root call — a `path`-scoped call for an invalid/
  traversal/nonexistent/non-directory subpath is 404 `not_found` instead,
  matching the content route's own collapse-many-causes precedent. Each
  entry no longer nests a recursive `children` field: the frontend fetches a
  directory's contents lazily, on first expand, via a separate `?path=` call
  for that directory, and caches the result itself — "not yet fetched" lives
  only in frontend state, never on the wire. Cached 5s per `(local_path,
  path)` pair (`AppState.files_tree_cache`) — walking a directory isn't free
  either.
- `GET /api/projects/{id}/files/content?path=<relpath>` → `FileContentView`
  via `files::read_file`. Missing `?path=` is 422 `validation` (matches the
  Git tab's diff routes). No `local_path` / dead folder, or `read_file`
  returning `None` (traversal, absolute path, unlisted/nonexistent path, or a
  directory given for a file) all collapse to 404 `not_found` — one case,
  matching the Git tab's "bad sha and no repo both mean not_found"
  precedent. Content reads are not cached (on-demand, one file, cheap, like
  the Git tab's diff routes).
- `GET /api/projects/{id}/files/download?path=<relpath>` (task 683) → the
  file's raw bytes via `files::read_file_download`. Same `?path=` contract as
  the content GET above and the same error mapping — missing `?path=` is 422
  `validation`, and no `local_path` / dead folder / anything `safe_path`
  rejects is 404 `not_found` with the identical `file not found: <path>`
  message. `DownloadFileError::TooLarge` is the one addition: 422
  `validation`, "file is larger than mesa can download". No new error code.

  **Why a route and not a client-side blob of `content`:** the content GET
  returns `content: ""` for a binary file and caps text at
  `FILE_CONTENT_CAP`, so building the download in the browser from that
  payload would hand the user an empty or silently truncated file — and
  binary and truncated files are precisely the two the viewer can show
  nothing useful for, which is where the button earns its place. So the
  affordance is offered for **every** file, unlike the editor.

  `Content-Type` is a **fixed** `application/octet-stream` — never sniffed,
  never derived from the extension, so a repo's own `.html`/`.svg` can never
  be served inline as same-origin markup off this API. `Content-Disposition`
  comes from the **existing** `content_disposition()` helper the attachments
  download uses (quoting + RFC 5987 escaping included), not a second copy.
  Gate: the standard `guard` only, like the content GET and the git reads —
  it is a read, so `require_agent_access` does not apply and the Content-Type
  gate doesn't fire on a GET. A download is a read and added no write of its own — rename and delete
  arrived later, on task 877's separate `/files/entry` route with its own gate
  (below); a **move** is still a non-goal.
- `GET /api/projects/{id}/files/raw?path=<relpath>` (task 801) → the file's
  raw bytes with a **real image mime type**, for an `<img src>`. Same `?path=`
  contract and the same `files::read_file_download` read as the download route
  above — missing `?path=` is 422 `validation`, `TooLarge` is 422, and no
  `local_path` / dead folder / anything `safe_path` rejects is 404
  `not_found`. What is new is a gate between the path resolve and the read:
  the extension allowlist (`files::image_mime`), which is the only thing that
  decides a content type on this API and answers 422 `validation`
  (`not a previewable image: <path>`) for everything else — see the section
  below. Response headers are fixed: `Content-Type: <the allowlisted mime>`,
  `Content-Disposition: inline; filename="…"` (the **same**
  `content_disposition()` helper the download and attachments routes use, with
  `inline` in place of `attachment`), `X-Content-Type-Options: nosniff` and
  `Content-Security-Policy: default-src 'none'; style-src 'unsafe-inline';
  sandbox`. Gate: the standard `guard` only, like the tree/content/download
  reads — it is a read, reachable in default mode and under `--lan`, and the
  Content-Type gate doesn't fire on a GET.
- `PATCH /api/projects/{id}/files/content` (task 327; same path as the GET
  above, body `{path, content}` — JSON, not a query string, so this mutating
  call stays inside the Content-Type CSRF gate, same reasoning as the
  attachments upload) → re-reads and returns the fresh `FileContentView` on
  success (every mutation in this API echoes the full updated object).
  `write_file`'s `NotFound` is 404 `not_found`; `Validation(reason)` is 422
  `validation`. Gated by `require_agent_access` — **not** the plain guard the
  read routes above use: writing
  file *content* under `local_path` is code-execution-adjacent (the bytes
  written can be a hook script, a git hook, anything that later executes),
  the same capability class the agents/hooks routes already guard — under
  `--lan` a peer who can already spawn an agent or run a hook in this folder
  gains nothing new here, so reusing that gate is the coherent choice, not a
  looser one.
- `POST /api/projects/{id}/files/content` (task 672; the same path as the GET
  and PATCH above, body `{path}` and nothing else — the new file is always
  empty, so there is no `content` field to cap or sniff a second time) →
  `files::create_file`, echoing the freshly read `FileContentView` for the new
  path on success, like every other mutation here. Gated by
  `require_agent_access` — the **same** gate as the PATCH, for the same
  reason: the bytes are written under `local_path`, and a peer who can already
  overwrite a file in that folder gains nothing new from being able to add
  one. Error mapping matches `create_fs_dir`'s: `NotFound` → 404 `not_found`
  (parent doesn't resolve, isn't a directory, or the write failed — plus the
  no-`local_path`/dead-folder rung its neighbours share), `Validation(reason)`
  → 422 `validation`, `Conflict` → 409 `conflict`.

  The handler **evicts the `files_tree_cache` entry for the created file's
  own directory** — key `(local_path, rel_key)`, where `rel_key` is the
  parent's relative path and `""` is the root — before responding. That is a
  requirement, not a nicety: the cache has a 5s TTL and the client refetches
  that level immediately, so leaving the entry in place would show a tree that
  does not contain the file just created. Only that one key is dropped;
  nothing about any other level changed.
- The tab reads one route it does not own: `GET
  /api/projects/{id}/git/file-log?path=<rel>` (mesa task 542) backs the
  per-file History pane below. It is documented with the other git reads in
  `docs/git-tab.md` — it is a `git log` shell-out with that tab's posture —
  but its `?path=` is gated by this tab's own `safe_path`, not by a
  git-output allowlist, because the path always comes from the file tree
  here. The commit a user then picks is diffed through the **existing**
  `GET /api/projects/{id}/git/commits/{sha}/diff?path=` route unchanged; no
  new diff endpoint exists for this feature.
- `PATCH`/`DELETE /api/projects/{id}/files/entry` (task 877) rename and delete
  one entry of the tree — a fifth route, described with the rest of that
  feature in its own section at the end of this file.
- Tree listing, content reads and the byte download stay standard-guard-only,
  like the Git tab —
  no agent-style gate (browsing executes nothing) and no Content-Type gate
  (GET-only). The four writes are the exception: content `PATCH`/`POST` and the
  entry `PATCH`/`DELETE` are all gated by `require_agent_access`, and all four,
  being mutations, sit inside the global Content-Type/CSRF gate — the `DELETE`
  included, since that gate's method set covers it and only its *path* rides
  the query string.
- Web UI: `FilesView` (`frontend/src/pages/FilesView.tsx`) under the project
  tabs — a left-hand expandable file tree (`.files-tree`, directories
  toggled open/closed in local component state, no deep-linking) and a
  right-hand **content half holding many open files as tabs** (task 670, see
  its own section below), registered like the Git/Agents/Diagrams tabs (a
  boolean `files` route prop threaded `App.tsx` → `ProjectTasksPage.tsx`'s tab
  bar + content switch). The root level loads eagerly with the tab (one
  `getProjectFiles(id)` call); each directory's contents load lazily on
  first expand (`getProjectFiles(id, path)`) and are cached in a
  `childrenCache: Map<path, DirState>` (`DirState` = `'loading' | 'error' |
  {entries, truncated}`) that lives for the component's lifetime, so
  collapsing and re-expanding a directory never re-fetches it — reset only
  on project change, same as `selectedPath`/`expanded`. A `truncated`
  directory shows its own inline note (`.files-tree-note`) rather than one
  global banner, since the cap is now per-directory (mesa task 410). At the
  phone tier the two panes are stacked (≤860px) and opening a file also
  *collapses* the tree behind a breadcrumb toggle (`treeOpen`, task 559),
  because a full tree above the file pushes the file below the fold; the flag
  is inert at every wider width, and the reasoning is in `docs/mobile.md`. A
  The viewer's header is `position: sticky` inside `.files-pane-body` (task
  697) — the pane is the only scroller, so the path, badges and the action
  group stay pinned at its top and Save/Revert/History/Download are reachable from
  the bottom of a long file instead of being a scroll back up; it is opaque
  and bleeds into the pane's gutters so the file passes fully behind it, and
  the pane gives up its top padding to the header for the same reason. Inert
  at the ≤860px tier, where the pane sizes to content and `main` scrolls.
  The header (`.files-header-actions`) carries up to five controls: Save and
  Revert file for an editable file, a rendered type's Preview/Source toggle,
  History, and **Download** (task 683), which is offered for every file —
  binary and truncated ones too — and sits last. It is a real `<button>`, not an `<a download>`,
  because the app's button chrome hangs off the `button` element selector in
  `index.css`; consequently the feature needed no new CSS. Clicking it
  `fetch`es `projectFileDownloadUrl()`, then clicks a throwaway
  `<a download={basename(path)}>` at an object URL it revokes immediately.
  Going through `fetch` rather than a plain link is what keeps a 404/422
  *inside* the pane (the API's own `error.message`, in the existing
  `saveError` slot) instead of navigating the SPA away to a JSON error page;
  the button is disabled while a download is in flight, mirroring Save. A
  non-binary, non-truncated, UTF-8 text file **opens in** a
  full-height code editor (`.files-editor-stack`, one CodeMirror 6 `EditorView`
  whose contenteditable `.cm-content` carries `.files-content-editor`) holding
  the current content — no Edit button and no mode to enter or leave (naru task
  2743, "Edit in place" below) — with Save and Revert file in the header
  (Cmd/Ctrl+S or Cmd/Ctrl+Enter saves) — the same draft/saving/error-state shape as `InlineEdit`, but
  purpose-built rather than reusing that component: `InlineEdit`'s
  click-anywhere-to-edit trigger would fight selecting/copying source code,
  and its fixed `rows={4}` textarea doesn't fit a whole file.
  That editor is `CodeEditor.tsx` (a transparent `<textarea>` over a
  Prism-coloured copy of itself until naru task 2742 moved it onto CodeMirror
  6; the overlay, its alignment rules and the `execCommand` plumbing went with
  it). It is syntax-coloured while you type by a grammar loaded per language
  from `editorLanguage.ts`: each is its own dynamic `import()`, so the chunk
  is fetched the first time a file of that language is opened and the editor is
  usable, plain, from the first frame. A Lezer `@codemirror/lang-*` package is
  used where CodeMirror ships one (Rust, JavaScript/TypeScript/JSX/TSX, JSON,
  Markdown, HTML, XML, CSS, Python, YAML, SQL, Go, PHP) and the long tail rides
  `@codemirror/legacy-modes` stream parsers; a `Makefile` uses the shell
  grammar, the closest CodeMirror has. `csv`, `tsv`, `elixir`, `graphql` and
  `kql` — and any token with no grammar — edit as plain text
  (`PLAIN_EDITOR_LANGUAGES` names the deliberate ones; the viewer still colours
  Elixir, GraphQL and Kusto with Prism). The theme (`editorTheme.ts`) has two
  halves with two sources: the chrome (text, gutter, caret, selection, active
  line, brackets, fold marks) is written in the app's CSS variables, so every
  theme in `docs/themes.md` recolours the editor live, and the token colours are
  read from the same Prism palette object the read-only viewer renders with, so
  the editor colours exactly what the viewer does. That palette
  (`syntaxHighlighter.ts`, naru task 3084) is one object for every theme whose
  colours are the theme's CSS variables — comments `muted`, keywords `accent2`,
  functions `accent`, strings `good`, numbers `warn`, tags and regexes `bad`,
  types a blend of `accent` and `good` — so switching theme (`naru theme use`
  or the Settings picker) recolours viewer and editor live. The **read-only viewer,
  rendered markdown, code fences and the diff views stay on Prism**; only the
  editor reads CodeMirror. This is also the only place a **markdown** grammar
  colours a whole file — a `.md` previews as prose (see below), but its Source
  view is markdown source, so `markdown`/`md` map to `lang-markdown`. Save errors
  (e.g. a 422 if the file changed underneath into something non-editable
  since it was loaded) render inline and keep the draft in the editor, mirroring
  `InlineEdit`'s own error handling. **Closing** a tab with unsaved edits discarded its
  draft silently until task 809, which put one inline prompt in front of that
  one click — the app's *first* confirmation (task 877's delete prompt is the
  second), and only where the close actually destroys work (see the task 809
  section below). Merely *switching* tabs
  discards nothing: see the tabs section below for which half of that changed
  in task 670 and why.
  Beside them sits a **History** toggle (task 542). Open, it renders
  `FileHistoryPane` — a vertical commit list (`.files-history-pane`) for the
  selected file — to the *left* of the content, which keeps rendering as
  normal; picking a commit swaps only that content half for
  `CommitSideBySidePane`, an old|new rendering of that commit's change to
  this file, with a `← File` affordance back. History state rides with the
  open tab, alongside its edit draft (see the tabs section) — one file's
  history can never be shown against
  another file's content. Opening History keeps the file on screen — the
  editor, or a rendered type's preview, beside the commit list — and a picked
  commit's diff takes its place until `← File` (the draft is untouched
  underneath; before naru task 2743 entering edit mode closed History). The
  pane's empty states are the
  Git tab's ladder plus one rung this route adds — an empty commit list
  means the file exists on disk but was never committed, a state, not a
  failure.
  `SideBySideDiff` (`frontend/src/components/SideBySideDiff.tsx`) does the
  splitting **client-side** from the same unified diff the Git tab renders —
  no second endpoint, no server-side split-diff format. It pairs each run of
  `-` lines opposite the matching run of `+` lines, renders the leftover of
  the longer run against a blank cell, and takes real line numbers from each
  `@@ -a,b +c,d @@` header. Everything before the first hunk is dropped (the
  pane already names the file, and `git show`'s commit header would
  otherwise be misread as content by the `-`/`+` prefix checks); a diff with
  no hunk at all — a binary file's `Binary files … differ`, an empty diff —
  falls back to rendering the server's text verbatim. Cells go straight into
  one four-column grid with no per-row wrapper, so both halves of a line
  share column tracks and stay aligned however a long line wraps. That flat
  emission is also what lets the phone tier turn the *same* markup into a
  unified diff in CSS alone — hence the `diff-split-l`/`-r` side class every
  cell carries, which nothing in the component reads (task 559,
  `docs/mobile.md`). Diff text
  is untrusted: every line is a plain text node in a `<span>`, classified by
  prefix for CSS only. The parser lives in `frontend/src/diffModel.ts`, shared
  with the Git tab's `DiffView` (`docs/git-tab.md`, naru task 2734).
  Tree-row and
  content-header tinting is still extension/language-derived:
  tree rows derive their tint client-side from `FileTreeEntry.name`'s
  extension via a local copy of `files.rs`'s extension→language table (the
  tree endpoint carries no `language` field, by design — see the API section
  above); the content pane uses `FileContentView.language` verbatim for its
  header tint. Both map onto the same five
  `--cyan`/`--magenta`/`--amber`/`--green`/`--red` accent classes
  (`.files-accent-*`), grouped by rough language category since the theme has
  far fewer hues than languages.
  Spec 277 originally shipped this tab with dependency-free color-by-extension
  only (no tokenizing highlighter); task 281 revisited that call and added
  real syntax highlighting via `react-syntax-highlighter`'s `PrismLight`
  build, registered for the same ~15 languages `EXTENSION_LANGUAGE`
  recognizes — the sync "light" Prism build was chosen over the async build
  specifically because the async build's per-language dynamic-import fallback
  pulls Prism's entire ~290-language catalog into the bundle even when only a
  handful are ever registered; an unrecognized language falls back to plain
  monospace `<pre>` text, matching the pre-281 behavior. Task 521 lifted that
  one-time registration (plus the vsc-dark-plus style and the token→grammar
  resolver `prismGrammar`) out of `FilesView.tsx` into a shared
  `frontend/src/syntaxHighlighter.ts`, so the same registered grammars now back
  both this tab and markdown fenced code blocks without registering twice or
  growing the bundle. `.md` files render as formatted markdown via the
  existing `Markdown` component (`frontend/src/components/Markdown.tsx`,
  already used for diagram frame cards) instead of raw/highlighted text —
  safe against untrusted content the same way (no raw HTML passthrough). That
  component carries `remark-gfm` (task 432), so GitHub-flavoured tables,
  strikethrough, task lists and autolinks render as real elements rather than
  raw pipe-and-dash source; it is a source-parser extension only and does not
  widen the no-raw-HTML guarantee. Fenced code blocks inside that markdown are
  themselves colour-coded (task 521): the component's `pre` override routes a
  block's ```` ```lang ```` tag through the same shared `prismGrammar`/PrismLight
  pair as this tab, so ` ```rust ` in a task description or frame card tokenises
  exactly like a `.rs` file here — a bare or unknown-language fence stays a
  plain monospace literal `<pre>`, and the highlighter only ever emits inert
  `<span>`s, so untrusted body text can't smuggle markup through it. A
  binary file still renders "Binary file — cannot display" instead of raw
  content; the no-`local_path` and dead-folder empty-state rungs render the
  same quiet-placeholder pattern as the Git tab, never a hard error.

## Open files: tabs and the one-level split (task 670)

The content half holds *many* open files, as a horizontally-scrolling strip of
tabs above the file, and can split once into two side-by-side panes each with
its own strip, active file and content. Frontend-only — every tab reads the
same `GET /api/projects/{id}/files/content?path=` the single pane always read,
and no route, `src/core/files.rs` function, store method or migration changed.

**The decisions live in `frontend/src/fileTabs.ts`**, unit-tested in
`fileTabs.test.ts` — same rule and same reason as `navOrder.ts` (CLAUDE.md):
what an open, a close or a drop *resolves to* is the part that ships wrong, and
it must be reachable by vitest rather than only by khora. `FilesView.tsx` keeps
the fetching, the DOM and the drag events; it measures tab rects and hands them
to `dropIndex`, and every state transition is one of that module's exports.

The model is a `left` pane, an optional `right` pane, a `focused` side and a
`ratio` — deliberately **not** a recursive pane tree. One split, side by side,
is the whole feature; a tree would be a data structure most of whose states no
UI can produce. Invariants the module preserves and its tests assert:
`right === null` implies `focused === 'left'`; a pane's `active` is `null`
exactly when it has no tabs and is otherwise one of them; no pane lists a path
twice.

- **Opening.** A tree click opens into the focused pane and activates it.
  Already open in that pane → activate, never a second tab. Already open in the
  *other* pane → focus that pane and activate it there, rather than minting a
  duplicate. Dedupe is therefore **per pane**, and the one place the same path
  is legitimately open twice is what the Split control produces (below). The
  tree's `selected` row highlight follows the focused pane's active tab.
- **Closing.** The × or a middle-click. Closing the active tab activates its
  right-hand neighbour, else its left. Emptying a pane while split *collapses*
  the split and the survivor takes the full width; emptying the only pane
  leaves the same "Select a file" empty state as before.
- **Tab menu (naru task 2730).** Right-click a tab, long-press it on touch, or
  press the menu key / Shift+F10 on a focused tab: **Close**, **Close others**,
  **Close to the right**, **Close saved**, **Close all** — each over that tab's
  pane only. An item that would close nothing is disabled. Escape (or Tab, or a
  click away) dismisses it. It reuses the workflow pin menu's classes
  (`.wf-pin-menu`), portalled to the body and clamped inside the viewport
  (`clampMenu`). The target sets are `fileTabs.ts::bulkCloseTargets`, the
  close itself repeated `closeTab` (`closeTabs`), so activation, focus and the
  split collapse follow the single close. Unsaved work is never dropped: the
  clean tabs close at once and the dirty ones stay open behind **one** inline
  prompt — "N unsaved files remain open", **Discard N and close** / **Keep** —
  split by `fileDirty.ts::splitBulkClose` with the single close's own rule, so
  a dirty file the other pane still holds closes here and keeps its draft.
- **Split.** Entered from the strip's **Split** button — which **copies** the
  active tab into a new right pane, because moving it would empty a one-tab
  source pane and collapse the split it just created — or by dragging a tab
  onto the right-hand edge zone, which **moves** it, and is refused (no-op)
  when it is the source pane's only tab, for the same reason. A
  `.files-pane-divider` sets the ratio, clamped to 0.15–0.85: a zero-width pane
  still holds tabs and a focus, i.e. state with no way back to it.
- **Drag.** Native HTML5 drag, not dnd-kit — this is a desktop-only affordance
  over two short strips, with none of the collision detection or sortable
  context the board and nav need. The dragged tab is held in a module-level
  slot rather than `DataTransfer`, because `dragover` has to *read* it to
  decide the drop and `getData` is deliberately blank outside `drop`. The drop
  index is the board's midpoint scheme (`dropIndex`); a same-strip drop at the
  tab's own index or the one just past it writes nothing, which is also what
  makes "dropped on itself" a no-op with no special case.
- **Per-tab state.** An open tab's draft, its Preview/Source choice, open
  History and selected commit are one `FileUiState` per path in `FilesView`, so
  flipping to another tab and back is lossless — a navigation that silently ate
  a half-typed edit would be a bug — and so, since naru task 2743, is leaving
  the Files tab or switching project (`fileDrafts.ts`, below). Closing the tab
  discards it — since task 809 behind a prompt when that is what the close
  destroys, but the mechanism is unchanged: every `TabsState` write goes through
  `FilesView`'s `commit()`, which drops the `FileUiState` of any path no longer
  in `openPaths()`. Only the **active** tab of each pane is mounted, so a dozen
  open files is never a dozen live syntax highlighters; `ContentPane` still
  carries `key={path}` so `useFetch` and the editor start clean per file,
  exactly as the pre-tabs `key={selectedPath}` did.
- **Lifetime.** Tabs, order, active tab, focus, split and ratio (`TabsState`)
  are **remembered per project** in `localStorage` under one key,
  `mesa-open-files`, so leaving the tab, switching project or reloading comes
  back to the same open set (mesa task 696). `frontend/src/openFiles.ts` owns
  that key — `fileTabs.ts` stays storage-free, the pure transitions module.
  `FilesView` seeds its state from `loadOpenFiles(projectId, narrow)` (at mount
  *and* on the render-time project-change reset) and persists with one effect
  on `[projectId, tabs]`; every mutation already funnels through `commit()`, so
  there are no save calls in the handlers.
  - Reads are **total**: absent, unparseable, non-object or structurally
    invalid all resolve to `emptyTabsState()`, and a salvageable entry is
    *repaired* rather than trusted — duplicate/non-string tabs dropped, an
    `active` that isn't in its pane pulled back to a member, an empty right
    pane dropped, `focused: 'right'` without a right pane corrected, `ratio`
    through `clampRatio`. A hand-edited or older-shape value can never render
    a state `fileTabs.ts`'s invariants forbid.
  - `narrow === true` folds a stored split via `collapseSplit()` **on load**:
    the tier fold below is edge-triggered, so a split stored at 1400px and
    restored at 360px would otherwise never be folded.
  - An empty state **deletes** that project's entry instead of storing an empty
    object, so the key doesn't accumulate noise.
  - Still **not** persisted, deliberately: `fileUi` (drafts, Preview/Source,
    open History, selected commit) — an unsaved draft surviving a browser
    restart is a different, riskier feature, so drafts are held in memory only
    (`fileDrafts.ts`: per project, for the page's lifetime) and die with the
    page; tree `expanded`/`childrenCache`/`treeOpen` and
    scroll; and anything server-side — no DB column, no migration, no API
    route, no CLI change. This is machine-local browser state, like
    `lastView.ts` / `lastFolder.ts` / `filesTreeWidth.ts`. There is still no
    URL hash deep-linking into the tree.
  - **Stale paths are not pruned.** A remembered file deleted or renamed on
    disk since is restored as a tab and shows `ContentPane`'s ordinary per-file
    fetch error; closing it drops it from storage. No validation round-trip, no
    reconciliation against the tree fetch. Task 877's rename/delete do re-point
    or close the tabs they touch, but only because *this* browser performed the
    write and knows which paths moved — a change made anywhere else is still
    unreconciled by the tab's tabs (the tree itself follows disk through
    `GET .../files/watch`, below).
- **Mobile.** No split below the **narrow** tier (≤860px): a two-up split of a
  360px screen is unusable, the Split control is not rendered, and a split open
  when the viewport crosses that tier is folded onto the focused pane. That
  fold is edge-triggered off `onNarrowTierChange()` in `phoneTier.ts` — which
  gained the narrow query for this, under that module's standing rule of one
  `MediaQueryList` **per tier** and never a second for the same one
  (`docs/mobile.md`). It is in JS rather than CSS for the same reason the
  Agent sidebar's pane tree is: the split is a React data structure, and a CSS rule
  could only *hide* the second pane, leaving state whose meaning no longer
  matches the screen. The strip scrolls horizontally at every width rather than
  wrapping — a wrapping strip changes height as tabs open, which moves the file
  underneath it. The phone tier's existing `treeOpen` breadcrumb collapse is
  untouched.
- **Keyboard.** No new global single-key shortcuts (`docs/keyboard.md`). Each
  tab's label and its × are real `<button>`s reachable by Tab, as is Split, and
  the editor's existing Escape-cancels / Cmd-Ctrl+Enter-saves bindings are
  unchanged. (Task 809 later added *chords* — `Alt+W`, `Alt+[`/`]` and
  `Cmd/Ctrl+F` — on a sibling suppression predicate; still no single-key
  shortcut, and the reasoning is in `docs/keyboard.md`.)

Non-goals of *that* task, deliberately: no new file operations, no recursive
or stacked splits, no third pane, and nothing about `SideBySideDiff`, the
markdown path or `syntaxHighlighter.ts` changed. (Task 672 later added exactly
one file operation — create — and task 877 two more — rename and delete — each
described in its own section below; **move** remains a non-goal.)

## Tree pane: drag-resize and collapse (task 671)

The tree half is a resizable, collapsible pane, the way the left nav (task 665)
and the agent sidebar's list rail (task 414) already are — before this it was a
hard-coded `width: 19rem`, too narrow for a deep tree and unshrinkable when you
only wanted the editor. Frontend-only: no route, no `Store` write, no new type.

- **Drag-resize.** A 6px `col-resize` handle on the pane's *right* edge — this
  is the left pane, so the mirror of the nav's and the agent rail's left-edge
  handles. It is absolutely positioned against `.files-tree-pane` rather than
  living in the tree, because the tree is a scroll box that would clip it and
  scroll it away. Listeners go on `document`, not the handle, so the drag keeps
  tracking when the pointer outruns it; `document.body` carries a
  `files-tree-resizing` class for the length of the drag (joining
  `body.nav-resizing` on one rule) so a sweep doesn't select text under it. The
  width is persisted **once, on drag end** — not once a frame. Double-clicking
  the handle resets to the default by *clearing* the stored key rather than
  storing the default, the nav's rule: a later change to the default should be
  picked up, not pinned by a leftover entry.
- **Collapse.** A `«`/`»` toggle in the pane's top-right shrinks it to a narrow
  rail carrying the expander; `.files-panes` is `flex: 1`, so the content half
  simply takes the freed width and keeps rendering its open tabs untouched.
  Same shape as `.sidebar.collapsed` and `.agent-sidebar-list-rail.collapsed`.

**State lives in `frontend/src/filesTreeWidth.ts`**, unit-tested in
`filesTreeWidth.test.ts` (CLAUDE.md's frontend-test invariant: testable logic
belongs in a pure module, not inline in a `.tsx`). It holds
`DEFAULT_FILES_TREE_WIDTH` (304 — the px twin of the old `19rem`, and the CSS
fallback must move with it), `MIN_FILES_TREE_WIDTH` (160, below which rows clip;
the collapse toggle, not the drag, is how you get smaller),
`clampFilesTreeWidth(width, max)` — `max` measured live off the layout by the
caller (`.files-panes`' right edge minus the content half's own 320px floor), so
it is not a constant in the module — plus `load`/`save`/`clear` and the
collapsed flag. Every path out of the module returns an in-range value or the
default: a stored value is as untrusted as a mid-drag pointer position, and the
component clamps again on mount and on every window resize, so the state never
*holds* an out-of-range width, it does not merely render one.

Both preferences are **localStorage**, machine-local, and **one global setting
for the Files tab across every project** — not per-project, not a store column,
no route, no place in a backup. Same posture as `navWidth`/`navCollapse`/
`lastFolder`. (They are therefore not reset by the project-change reset that
clears tabs, `expanded` and `childrenCache`.)

Two things about the layout are load-bearing:

- **The width is a CSS custom property (`--files-tree-width`) on the pane,
  never an inline `width`.** At ≤860px the panes stack and the pane relaxes to
  `width: auto`; an inline width would beat that rule and hand a 390px screen a
  drag-width tree — exactly the trap `navWidth` documents.
- **The collapse is CSS-only, and every rule for it lives in one
  `@media (min-width: 861px)` block.** The rail and the tree are both always
  rendered; below the wide tier there is simply no rule to hide either, so the
  collapsed flag cannot leak into the stacked layout. That is what keeps it
  independent of the phone tier's `treeOpen` (task 559), which collapses the
  tree behind a breadcrumb toggle at ≤600px and is inert above it: neither flag
  reads the other, and no new `matchMedia` was introduced — the breakpoint stays
  in CSS alone (`docs/mobile.md`). `treeOpen`'s own hide rule moved from the
  `<ul>` to the pane, so a phone-tier collapse takes the wide tier's toggle with
  it instead of leaving a lone `«` above the file.

Scope is the tree pane only: the `files-panes` split ratio divider (task 670),
`FileHistoryPane` and the editor stack are unchanged.

## Creating a file from the tree (task 672)

The surface's one create. Scope is deliberately a *file*: no duplicate, no
folder create (that stays `POST /api/fs/dirs` in the new-project picker, on
`require_agent_access` like this route), and no implicit intermediate directories —
`create_file` is one `fs::write`, never `create_dir_all`. Rename and delete were
out of scope here and arrived in task 877, whose section at the end of this file
reuses this one's containment rule; a **move** is still a non-goal.

- **The affordance.** A `+` on every directory row (`.files-tree-add`), and one
  for the project root in the tree pane's header rail (`.files-tree-head`,
  beside the collapse toggle — the root has no row of its own to hang it on).
  Revealed on hover and on `:focus-visible`, so it stays reachable by Tab
  without adding permanent noise to a column of paths, and always visible under
  `@media (hover: none)`, where there is no hover to reveal it with. A
  directory row's own `onClick` toggles that directory, so the button
  `stopPropagation()`s.
- **The naming row.** Clicking `+` opens an inline `<li>` with an autofocused
  input as the first child of that directory (root creates go at the top of
  `.files-tree`), expanding the directory first so the row has somewhere to
  appear. Enter submits, Escape cancels, blur cancels; at most one row is open
  at a time, which is why `FilesView` holds a single `newFileParent: string |
  null` (`''` = root) rather than a set. The input is never `disabled` while
  the create is in flight — a browser blurs a control it disables, and blur
  cancels — so "busy" is enforced in the submit handler instead.
- **The naming rules are a pure module**, `frontend/src/newFile.ts` with
  `newFile.test.ts` (CLAUDE.md's frontend-test invariant: logic worth testing
  lives in a module, not inline in a `.tsx` — the rule that produced
  `navOrder.ts` and `fileTabs.ts`). `newFilePath(parent, name)` trims and
  answers either the relative path to POST or a rejection reason, applying the
  client-side twin of the server's single-component checks (empty, `.`/`..`,
  any `/`, `\` or NUL). The server stays authoritative: this copy exists to
  turn an obviously bad name into an instant inline message instead of a round
  trip, never to be the boundary. A rejected name fires no request; a server
  409/422/404 renders in the same place and keeps the row open, the same shape
  as the editor's inline `saveError`.
- **After a create.** The target directory is expanded, its `childrenCache`
  entry replaced by a fresh `getProjectFiles(projectId, dir)` (root creates
  re-fetch the root through the tab's own loader) — which sees the new file
  because the handler already evicted the server's 5s tree-cache entry for that
  level — and the new file is opened in the focused pane through `fileTabs.ts`'s
  `openFile` via the existing `commit()`, never a hand-rolled `TabsState`
  transition. The file is empty and non-binary, so it opens straight in the
  editor with the caret in it (`focusEditor`); that is how content gets in.
- **An empty project root now renders the tree pane** with a
  `This folder is empty.` row inside `.files-tree`, instead of replacing the
  whole layout with a placeholder. The layout has to exist for the root's `+`
  to exist, and an empty project is precisely when creating the first file is
  wanted.
- **No new keyboard surface** (`docs/keyboard.md`): the `+` and the input are
  ordinary focusable controls, no global single-key shortcut. The naming row
  lives inside `.files-tree-pane`, so the pane's width/collapse (task 671) and
  the phone tier's stack (task 559) apply to it unchanged.

## Inline images (task 801)

An image in the tree used to be "Binary file — cannot display", and a
`![](./logo.png)` in a rendered `.md` was a broken-image icon: the content GET
returns `content: ""` for a binary file, and nothing on this API would hand a
browser bytes it would paint. `GET .../files/raw` is that one route, and its
whole design is about giving up as little as possible to get it.

**The extension allowlist is the boundary.** `files::image_mime` maps a
path's lowercased final extension to one of exactly eight types — `image/png`,
`image/jpeg`, `image/gif`, `image/webp`, `image/bmp`, `image/x-icon`,
`image/svg+xml` — and answers `None` for everything else, which the route
turns into 422 before it reads a single byte. There is no sniff, no
fallback type and no `text/html` anywhere on this API: an extension not on
that list cannot come back from this route *at all*, so "which content types
can Naru emit for repo bytes" is answerable by reading one `match`. Only the
final extension counts, so `foo.png.html` is an `.html` file and is refused.

The allowlist is checked **after** `safe_path` and before the read, so the two
refusals never blur: anything that escapes the root is 404 `not_found`
(`?path=../../etc/passwd` and `?path=../logo.png` alike, image extension or
not), exactly like every other read on this tab, and 422 means only "inside
the repo, not an image". Ordering it this way keeps the route from becoming an
oracle that tells a caller which of the two it got wrong, and resolving a path
is cheap — the allowlist still stands between a non-image and any file read.

**`/files/download` is deliberately not relaxed.** It keeps its fixed
`application/octet-stream` + `Content-Disposition: attachment` and serves
every file; raw serves only images and always `inline`. Two routes, two
postures — merging them would mean either sniffing types on the download (the
thing its own docs above rule out) or letting the inline route serve
arbitrary bytes. The gate script asserts the download's headers precisely
because raw is the change that could have tempted a relaxation.

**An SVG gets a real mime only because of how it is consumed.** `image/svg+xml`
is same-origin markup that can carry script, so it is the one entry on the
list that would be dangerous served naively. Three things hold it: it is only
ever loaded through an `<img>` element (which never runs script in an SVG),
`X-Content-Type-Options: nosniff` stops a browser re-deciding the type, and
`Content-Security-Policy: default-src 'none'; style-src 'unsafe-inline';
sandbox` neuters the document if it is ever opened directly — no fetches, no
script, no same-origin identity. Removing any one of the three is what would
make this unsafe; they ship together or not at all. (`style-src
'unsafe-inline'` is the single concession, so a legitimate SVG's inline
`<style>` still paints.) The content GET's `language_of` also learned `"svg"`,
so an `.svg` opened in the editor is still ordinary text with syntax colour —
raw is about how it is *rendered*, not about reclassifying it.

**This is also why raw never grows a `text/html` entry, and why a different
route (`docs/artifacts.md`) is allowed to serve exactly that content type.**
Raw serves arbitrary **repo files** — bytes a browser would treat as an
ordinary same-origin document the moment it saw `text/html`, with Naru's own
origin and cookies reachable from inside them, and there is no CSP that makes
that safe for content this unbounded and this uncontrolled. The artifacts
render route serves a **record Naru itself created and validated**, capped
and content-type-checked at write time, stamped with a CSP
(`sandbox allow-scripts`, no `allow-same-origin`) that strips the document's
origin before anything in it can run. Same content type, opposite trust
model — see `docs/artifacts.md` for the full reasoning.

**Markdown image resolution is client-side and refuses more than it
resolves.** `frontend/src/markdownAssets.ts`'s `resolveMarkdownImageSrc(fileDir,
src)` answers the repo-relative path to load, or `null` for "render no image".
Relative sources resolve against the **markdown file's own directory**
(`fileDir`, `""` at the root), a leading `/` against the repo root, and the
result is served through the raw route. `null` — rendered as inert muted alt
text (`.markdown-img-missing`), never a broken-image icon — covers `http:`/
`https:`/`data:`/any other scheme, protocol-relative `//host/…`, a bare
`#anchor`, and any `..` chain that walks above the repo root, so the browser
never issues a request Naru would have to refuse. `Markdown.tsx` gained one
optional `resolveImageSrc` prop for this; every other caller omits it and
keeps react-markdown's own `img` untouched. `frontend/src/fileImage.ts` holds
the client's mirror of the server allowlist (same relationship
`syntaxHighlighter.ts` has to `language_of`) and decides when the *content
pane itself* shows an image instead of the binary placeholder.

Relative markdown **links** (`<a href>`) are still **not** rewritten — a
`[see](./other.md)` remains whatever react-markdown makes of it. Resolving
those means navigating the SPA into another file tab, a different feature with
its own questions (which pane, does it open a tab, what about a link out of
the repo); images are a render, links are a navigation.

`scripts/files-check.sh` is the gate: it seeds a throwaway project folder (a
real PNG, an SVG in a subdirectory, an `.html`, an `.md` and an extensionless
file), asserts the mime/`inline`/`nosniff`/CSP headers and byte-identical
bodies for both image types, the 422 for every non-image, the traversal and
missing-`?path=` cases, the download route's unchanged headers, and — in
**both** serve modes — that raw is reachable while the PATCH write keeps its
`require_agent_access` + Content-Type gate.

### Zoom and pan (naru task 2731)

An image opens at **fit** — the whole image visible in the pane, never scaled
up past 100%, so a small image shows at its own size — and can be zoomed and
panned like an IDE's image viewer instead of by resizing the window. The
maths is `frontend/src/imageZoom.ts` (fit scale, zoom about a point, the zoom
and pan bounds, the wheel and key mapping), with unit tests beside it;
`FileImageBody` in `FilesView.tsx` only measures, routes events and applies the
view as an inline size plus a `translate`.

| Input | Effect |
| --- | --- |
| Ctrl/Cmd + wheel, trackpad pinch | Zoom about the pointer |
| Two-finger pinch (touch) | Zoom about the pinch centre (moving both fingers also pans) |
| Wheel / two-finger scroll | Pan, once the image is larger than the pane |
| Drag, one-finger drag | Pan |
| Double-click | Toggle fit ↔ 100% (about the click point) |
| `+` / `=`, `-` | Zoom in / out one step (×1.25) about the centre, image stage focused |
| `0`, `1` | Fit, 100% |
| Toolbar | Zoom out, the current percent, zoom in, Fit, 100%, and the image's natural pixel size |

- **Range:** 10% to 3200% (`MIN_ZOOM`, `MAX_ZOOM`). An image whose fit is
  below 10% (a very large one) can still go down to its fit.
- **Pan bound:** on an axis where the image is smaller than the pane it is
  centred; where it is larger, it moves only until its edge meets the pane's
  edge, so it can never be panned out of view.
- **Wheel capture:** the wheel listener is native and non-passive on the
  stage only, so Ctrl/Cmd + wheel (and a trackpad pinch, which browsers send
  as one) zooms the image and not the page; outside the stage the browser's
  own zoom is untouched. A plain wheel over a fitted image is let through.
  Ctrl/Cmd + `+`/`-`/`0` are left to the browser everywhere.
- **Touch:** the stage is `touch-action: none`, so on the phone tier a drag or
  pinch on the image is the image's and never scrolls or zooms the page.
- **Pixel art:** `image-rendering: pixelated` only above 100%; below it the
  browser's smoothing keeps a downscaled photo legible.
- **State:** the view is per pane per open tab, in `FilePane` (not `fileUi`,
  which is keyed by path alone — the same image in both halves of a split zooms
  independently). It survives a tab switch, is dropped when the tab closes so
  reopening starts at fit, and is stored as "fit" rather than numbers while at
  fit, so a fitted image refits as the pane resizes. A zoomed view is re-bounded
  on every render, so a resize never strands it.
- **SVG without a size of its own** (no `width`/`height`) is given the
  replaced-element default of 300 × 150 if the browser reports a natural size
  of 0.
- The failure fallback is unchanged: anything the `<img>` cannot decode is
  "Binary file — cannot display."

## Inline video and audio (naru task 1751)

`GET .../files/raw` also plays media. `files::media_mime` is a second
extension allowlist beside `image_mime` (final lowercased extension, no sniff,
disjoint from the images): `mp4`/`m4v` `video/mp4`, `mov` `video/quicktime`,
`webm` `video/webm`, `m4a` `audio/mp4`, `mp3` `audio/mpeg`, `wav` `audio/wav`,
`ogg`/`oga` `audio/ogg`, `aac` `audio/aac`, `flac` `audio/flac`. The order is
unchanged: `safe_path` first (404), then the allowlists (422 for anything on
neither), so the route is no oracle. A media response carries the same
`inline` + `nosniff` + sandboxing CSP as an image, plus `Accept-Ranges: bytes`;
an image response is byte-identical to before (no `Accept-Ranges`).

**Range support is required, not a nicety** — Safari refuses media without it,
and seeking needs it everywhere. `files::parse_byte_range` handles one
`bytes=a-b`, `a-` or `-n`: 206 with `Content-Range: bytes a-b/total`, 416 with
`Content-Range: bytes */total` when the start is past the end (or `-0`, or an
empty file). A malformed header, another unit or several ranges are ignored
(200, whole file, which RFC 9110 allows). A partial read seeks and takes only
the slice (`files::read_file_range`, no whole-file read), and one 206 is
capped at `MEDIA_RANGE_CHUNK` (8 MiB) — `bytes=0-` of a huge video answers with
the first chunk and an honest `Content-Range`, and the player asks again. The
crate has no streaming-body dependency, so a request with no usable `Range`
still reads the file whole under the 100 MiB download cap (422 above it).

The client mirror is `frontend/src/fileMedia.ts` (`mediaKindForPath`), and
`ContentPane` renders `<video controls>` / `<audio controls>` at
`projectFileRawUrl`. `mov` and `m4a` depend on codec: the element's `error`
event swaps the player for a short note with a link to `/files/download`.
`scripts/files-check.sh` pins the headers, a 206 slice byte-identical to the
file, a suffix range, 416 and the traversal 404.

## Editor affordances: gutter, status bar, indentation, find, dirty tabs (task 809)

Four slices that make the pane behave like an editor rather than a textarea.
**Frontend-only**: no route, no `src/core/files.rs` function, no store method,
no migration, and it left the surface with the same two writes it already had
(`PATCH` content, `POST` create — the entry writes are task 877's, below).
Everything here is a rendering or a keystroke.

As everywhere in this app, the decisions are pure modules with vitest
coverage and the `.tsx` files hold only the DOM: `editorStatus.ts`
(caret/line arithmetic), `editorInput.ts` (indent unit, the Escape-then-Tab hatch, the one contiguous edit between two texts),
`editorLanguage.ts` / `editorTheme.ts` (which grammar and which colours the editor takes),
`fileFind.ts` (matching, stepping and — naru task 2743 — the edits a replace
makes), `goToLine.ts` (what the go-to-line prompt's text means), `wordWrap.ts`
(the stored preference), `fileDirty.ts` (what "unsaved" means, and what a
change on disk means for a draft) and `fileDrafts.ts` (where drafts wait while
the tab is not mounted, and the unload warning), plus `cycleTab` in
`fileTabs.ts` and `shouldIgnoreFilesShortcut` in `keyboardScope.ts`.

- **Line numbers and a status bar.** In the editor the gutter is CodeMirror's
  (`lineNumbers()`, a fold gutter, and the active line's number picked out): each
  logical line is a real line element, so the numbers are **correct under soft
  wrap** — a wrapped line keeps its one number beside its first visual row — and
  CodeMirror sizes the gutter to the widest number it holds. It sits outside
  `.cm-content`, so a copied selection is code and nothing else. In a read-only
  viewer (a truncated file, a table-less CSV preview) it
  is still a sticky-left column beside the code — `aria-hidden`,
  `user-select: none`, one `<pre>` of newline-joined numbers inheriting the row's
  font metrics — aligned *by construction*, never by measurement. (Until task
  2742 the editor's gutter was the same kind of hand-aligned layer behind a
  transparent textarea, and was hidden under wrap.)
  - **"By construction" costs one `!important` on the viewer, and it is
    load-bearing.** react-syntax-highlighter puts vsc-dark-plus's
    `pre[class*="language-"]` block *inline* on the `<pre>` it emits —
    `font-size: 13px; line-height: 1.5` — and `customStyle` overrides only
    margin/padding/background, so the highlighted path is 19.5px per line while
    a 0.8rem/1.4 gutter or find layer beside it is 17.92px. That is 1.58px of
    shear per line: a full line wrong by line 12 and two by line 30, on every
    file with a registered grammar, i.e. the case users hit most. The viewer
    therefore states the metrics once on the container (`.files-code-layout`) and
    forces the Prism `<pre>`/`<code>` back to them (`.files-code-main pre`). An
    inline style beats any class selector, so `!important` is the mechanism, not
    a shortcut — and the metrics living on the container is what makes "inherit"
    mean the right thing for the code, the numbers and the highlights at once.
    The editor needs none of this: `.files-editor-stack` states the font once and
    CodeMirror inherits it, with the gutter and the text in the same line boxes.
  - **`tab-size: 4` is part of the viewer's metrics, and `font: inherit` does not
    carry it.** The `font` shorthand resets the font properties and nothing
    else, so the Prism `<pre>` forced back to the row's font kept
    vsc-dark-plus's inline `tab-size: 4` while the gutter and the find layer
    beside it used the initial 8 — on a tab-indented file with a grammar (Go,
    shell) every highlight landed four columns right per leading tab. The row
    states it beside the other metrics; the editor's `tabSize` is the same 4, so a
    tab-indented file is the same width in the editor as in the viewer.
  - The view-mode row is also `width: max-content`: a `position: sticky`
    column is clamped to its containing block, so a row only as wide as the
    scroller lets the gutter detach and scroll away once a minified file or a
    long import line is scrolled further right than that.
  - **That row's sideways scroll is caught by its own box**
    (`.files-code-scroll`), not by the pane. The pane's three bars — header,
    find bar, status bar — are sticky on the vertical axis only, and `top`/
    `bottom` pin nothing sideways, so a `max-content` row overflowing the *pane*
    slid all three leftwards out from under the code and off screen, and in
    history mode dragged the commit list with them. Making them stick sideways
    too is not the fix it looks like: a sticky box is clamped to its containing
    block, so `.files-content` would have to be `max-content` wide as well, and
    everything else in that column — rendered markdown, the history layout, an
    error line — would then lay out at the width of the file's longest line,
    prose included. Two boxes, because a scroller's own children are clamped to
    its width: the row that overflows and the box that scrolls it cannot be the
    same element. Vertical scrolling is untouched (the box's height is its
    content's), and this is what vsc-dark-plus's inline `overflow: auto` on the
    Prism `<pre>` already did for every highlighted file before the gutter
    existed.
  - The status bar (`.files-status-bar`) is pinned to the bottom
    of the pane the way the header is pinned to its top, and carries Ln/Col over
    the editor (from `CodeEditor`'s `onCaret`, reported on every selection or
    document change), the line count, the language and the wrap toggle. **Not by
    the same mechanism**, though: the header sticks at the *start* of the flow and
    is on screen from the first paint, while a sticky *bottom* only engages once
    the column outgrows the scrollport — so on any file shorter than the pane the
    bar would sit in normal flow under the last line with dead pane below it.
    `.files-content` is a full-height flex column (`min-height: 100%`) and the
    bar takes the slack with `margin-top: auto`; sticky carries the long-file
    half. The 0.5rem that used to be the header's bottom margin is the column's
    `gap`, so the auto margin cannot eat it. Sitting *flush* is a third thing
    again, and it is the pane's: a sticky box pins against the scroll
    container's content box, so the pane's own 0.5rem bottom padding left the
    bar 8px short of the bottom edge with the scrolled file painting through the
    strip below it. The pane gives that padding up wherever this bar is rendered
    (`.files-pane-body:has(.files-status-bar)`), which fixes both halves at once
    — the column is `min-height: 100%`, so it grows by the same 0.5rem — and a
    negative bottom margin on the bar does not, since it moves the box and not
    the pin.
  - **In this pane the editor stack takes the pane's height** rather than the
    base rule's 60vh (`.files-content > .files-editor-stack { flex: 1 }`), and
    gives up its resize grabber with it. The status bar is what made the
    difference conspicuous: with the column full-height and the bar taking its
    slack, any window taller than 60vh put the Ln/Col readout at the pane's
    bottom edge with a band of empty pane between it and the last line — and the
    editor's own scroller nested inside the pane's. An IDE's editor fills its
    pane. Scoped to this context rather than changed on the base rule, because
    the Scripts page's body box is one field of a form, where a fixed 18rem and
    a grabber are right; `min-height: 12rem` still holds the box open on the
    stacked/narrow tier, where the pane is sized by its content. CodeMirror's own
    element is absolutely positioned inside the stack, so the editor's content
    never drives the box's height and the code scrolls inside it.
  - **Two line counts, deliberately** (`lineCount` vs `viewerLineCount`): an
    editor shows a trailing newline as a real empty last line the caret can sit
    on and a `<pre>` swallows one, so the editor and the viewer count
    differently. In the editor the gutter's numbers are CodeMirror's own and the
    status bar's count is `lineCount(draft)`, which follows the same rule; in a
    viewer `viewerLineCount` drives *both* the gutter and the bar, which is what
    makes it impossible for the bar and the last number beside it to disagree.
  - **Soft wrap** (`wordWrap.ts` — localStorage, one global setting for the tab,
    same posture as `filesTreeWidth.ts`; held in `FilesView` so both panes of a
    split and every tab agree on it, and threaded as far as a markdown file's
    frontmatter panel, so one pane never renders its two halves under two
    different wrap rules) reaches the editor as `EditorView.lineWrapping` in a
    compartment, and the gutter stays. **The viewer still hides its gutter under
    wrap**, and that is a **known gap** that only the editor has closed: a wrapped
    logical line is several visual rows, and the viewer is one Prism tree whose
    spans cut across line boundaries, so giving each logical line its own grid row
    would mean rewriting somebody else's markup by offset — precisely what the
    `FindLayer` overlay exists to avoid. That is not a measurement problem, so it
    is not fixed by measuring more carefully.
- **Editing keys are CodeMirror's, bar a few** (task 2742). `editorInput.ts` is
  trimmed to the three decisions that are this app's own — `detectIndentUnit`,
  `tabEscapeAfter` and `replacementRange` — and everything the old module
  hand-wrote (`editorKeyEdit`, `autoIndent`, `typeOverStepsPast` and their
  auto-close rules) is CodeMirror's now: Enter's auto-indent
  (`insertNewlineAndIndent`, plus `indentOnInput`), `closeBrackets()` (closing a
  pair, typing over its closer, Backspace between an empty pair),
  `indentMore`/`indentLess`, and the undo history, which is CodeMirror's own
  rather than the browser's. `keymap.of([...])` is Tab/Shift+Tab, Mod-d,
  `closeBracketsKeymap`, `defaultKeymap`, `historyKeymap` and `foldKeymap`; the
  chords are listed in `docs/keyboard.md`. Search is deliberately **not** in it:
  CodeMirror's search panel is not installed and `searchKeymap` is not bound, so
  the find bar is the only find UI, and it paints through `matches`. The keys
  `CodeEditor` decides itself sit in one `Prec.highest` keydown handler, ahead of
  every keymap, so no built-in binding can shadow them:
  - **A composing keystroke is never ours.** The handler returns on
    `event.isComposing` before anything else: the Enter or Escape that commits or
    abandons an IME candidate belongs to the IME.
  - **Escape is `onCancel`, once the cursors are one.** With several selection
    ranges the first Escape is CodeMirror's `simplifySelection` and collapses
    them, and `onCancel` is not called; the next Escape is the caller's, the way
    every editor spends the first one. The Files tab passes `onCancel` only
    while its find bar is up (it closes the bar): there is no edit to leave, so
    with no bar Escape stays CodeMirror's own.
  - **Cmd/Ctrl+S and Cmd/Ctrl+Enter are `onSave`**, and only when the caller
    passed one. The key is swallowed as well as handled — the browser's own
    Cmd/Ctrl+S opens Save Page, which offers to write an HTML copy of the app
    over the user's file — but a form with no `onSave` (the Scripts body box)
    keeps the browser's behaviour rather than silently eating the key, and its
    Cmd/Ctrl+Enter does nothing: CodeMirror's own `Mod-Enter` ("insert blank
    line") is left out of the keymap, so the chord never becomes an edit.
  - **Escape arms one Tab as a plain focus move** (`tabEscapeAfter`), the
    CodeMirror convention, and any other typed key disarms it (a held modifier
    does not, or Escape-then-Shift+Tab would disarm itself). Taking Tab from the
    browser otherwise takes the last keyboard route out of the box on any
    indented line: Tab inserts, and Shift+Tab only falls through once there is
    nothing left to dedent. That is a keyboard trap (WCAG 2.1.2) — worst on the
    Scripts page, where this editor is one field of a form whose other controls
    sit below it and nothing binds Escape at all (`docs/scripts.md`).
  - **The indent unit is the file's, not this repo's** (`detectIndentUnit`).
    This editor browses arbitrary repos — Naru's own `src/*.rs` is four spaces
    and `scripts/*.sh` is tabs — and a hardcoded two spaces indented both
    wrongly, the second one *mixedly*, writing tabs-and-spaces back to disk from
    a tool opened to change one line. The rule is a tally of the leading
    whitespace of the first 200 indented lines — most common width wins, ties to
    the narrower, tabs winning outright when they outnumber every single space
    width — with `INDENT_UNIT` as the fallback for a file with nothing to learn
    from. It is re-read from `value` as the file is edited (a file that starts
    empty learns its indentation from the first block typed into it) and handed
    to CodeMirror's `indentUnit` through a compartment, so Tab, block indent and
    auto-indent all use it. It decides what a *new* indent looks like and never
    rewrites indentation already on disk. `tabSize` (how wide a tab *draws*) is a
    fixed 4, the viewer's value, so the two draw a tab-indented file alike.
  - **Cursors and selection beyond one caret.** Alt/Option-click adds a cursor, as
    does the platform's own Cmd-click (macOS) or Ctrl-click (elsewhere;
    Ctrl-click is a right-click on macOS, hence the split); Alt-drag is a
    rectangular selection (`rectangularSelection` + `crosshairCursor`);
    Cmd/Ctrl+D selects the next occurrence of the selection
    (`selectNextOccurrence`); other occurrences of the selected text are
    highlighted (`highlightSelectionMatches`). Alongside them the editor draws the
    active line and its gutter number, matching brackets, and a fold gutter.
  - **The `value` is controlled with one rule** that keeps the caret and the undo
    history intact: a `value` equal to what the editor already holds is never
    applied — the owner echoing back the text this editor just reported is the
    common case, and re-setting the document there would reset both. A `value`
    that really differs (a reload from the watch stream, the other pane of a
    split typing into the same draft) is applied as **one contiguous replacement**
    (`replacementRange`: common prefix and suffix give the span), so the caret maps
    through it instead of jumping and a fold stays put, and it is kept **out of the
    editor's undo history**, since it is not this editor's edit. Props other than
    `value` reach the one `EditorView` as transactions on compartments (language,
    wrap, indent unit, token colours), never a rebuild, which would drop the
    history and the caret.
- **Find in file** (`Cmd/Ctrl+F`) is a literal scan **unless the regex toggle
  is on** (naru task 2743, "Replace" below) — a query is typing, not a pattern
  language, until the user says it is one. Case folding is per *character*
  rather than `text.toLowerCase()`, because `'İ'.toLowerCase()` is two code
  units and a lowercased copy is no longer offset-for-offset the string about
  to be highlighted. Whole-word demands a boundary only on the sides the query
  itself ends in a word character (VS Code's rule), so `(x` still finds `f(x)`.
  Capped at `MAX_FIND_MATCHES` (2000), found one *past* the cap so the `2000+`
  label is exact rather than "the array happened to be full".

  **Highlights are painted differently in the two panes, with the same classes.**
  The viewer lays one inert `<pre>` of the same text over untouched Prism
  output (`FindLayer`, `frontend/src/components/FindLayer.tsx`), never spliced
  into Prism's markup, whose nested spans cut across match boundaries: the worst
  a bug in an overlay can do is misplace a background. The editor has no overlay
  (task 2742). `CodeEditor` takes `matches` and `current` as props and turns them
  into **mark decorations** on the real text, in a state field of its own:
  `files-find-hit`, plus `current` on the one being stepped to. The decorations
  are mapped through edits, so a highlight never sits on the wrong text in the
  frame between a keystroke and the owner's re-search, and the offsets are
  clamped to the document with empty ranges dropped (the offsets were computed
  against the owner's copy of the text, and a mark decoration may not be empty).
  They are the classes the viewer's layer paints with, so what "current" looks
  like cannot drift between the panes; in the editor the text keeps its colour
  (`.files-editor-stack .files-find-hit { color: inherit }`) and only the
  background is added. Being decorations on the text itself, they travel with
  soft wrap and scrolling and have no alignment rule to keep.

  Revealing a match deliberately does **not** focus the editor — the bar keeps
  the caret so Enter keeps stepping. The handle's `reveal(start, end)` selects the
  range and scrolls it into view with CodeMirror's own measured
  `scrollIntoView`, `nearest` on both axes (a 36px vertical and a 24px
  horizontal margin), so a match already on screen does not move the view and
  one off either edge, or past a long line's right edge, is brought in —
  **in both wrap modes**. The arithmetic that used to do this (`scrollTopForLine`
  and the gutter lead-in on a textarea with no element to scroll to) is gone with
  the textarea. Because focus stays in the bar, the editor styles its selection
  background the same focused or not (`editorTheme.ts`): browsers paint an
  unfocused selection faintly or not at all, and the stepped-to match is a
  selection.

  **The viewer's reveal is a real `scrollIntoView` on the current `<mark>`
  vertically, and `scrollLeftForBox` sideways** — armed by `pendingReveal`, a ref
  that `reveal()` sets and an effect in `FilesView` consumes, and **not** by a
  dependency list, because a step is an event and neither value it could be
  inferred from says so: `matches` is a fresh array on every keystroke, so
  listing it scrolled the pane back to the match on every character typed while
  the caret was elsewhere, and `current` alone misses the legitimate no-op step
  (`(0 + 1) % 1 === 0` — Enter on a one-match file), which leaves the counter
  reading "1 of 1" over a view that has not moved. (Over the editor, `reveal()`
  calls the editor's handle directly; a search-result landing, which arrives
  before the editor has mounted, reaches it through the same effect.) The vertical half is
  correct in both wrap modes and needs nothing else — the element exists, so the
  browser is the thing that knows where it ended up — except for the one thing
  `block: 'center'` will not do, which is *not* scroll: it re-centres
  unconditionally, so stepping between two matches on one screenful threw the
  file by half a pane on every Enter while the editor beside it (whose reveal is
  `nearest` on both axes) sat still on the same keystroke. `boxNeedsReveal` is
  that missing test, asked about the *readable* band rather than the scrollport —
  the sticky block covers its top and the status bar its bottom, and a match
  painted under either is not one the reader can see. (`block: 'nearest'` is not
  the answer: it would land the match flush at the scrollport's top edge, i.e.
  behind the header.) The sideways half cannot be left to it:
  `.files-code-gutter` is `position: sticky` over the left edge of
  `.files-code-scroll`, and `inline: 'nearest'` brings a match lying left of the
  current view flush to that edge — under the numbers, with the counter and the
  `.current` class both reporting success, repaired by one more step, which is
  the flaky-not-broken signature this pane has produced before.
  `scrollIntoView` has no notion of an overlay; the scroller has a real
  `scrollLeft` and the gutter a real `offsetWidth`, so the correction is a pure
  function (`scrollLeftForBox`) fed the viewer's numbers. It takes the obscured
  band as an argument rather than owning one, and the viewer's number is the
  gutter's width **plus `.files-code-main`'s 0.5rem channel**, so a match
  revealed from the left arrives with a column of code beside it rather than
  flush against the numbers.

  **A fresh search anchors on what you are looking at** — the caret in the
  editor, and in a viewer the first line still on screen, measured off the
  pane's scroll (`lineAtScroll` + `offsetForLine`). Anchoring at 0 made Cmd+F
  halfway down a 2,000-line file land on the first match at the *top* and
  `scrollIntoView` yank the pane there. "On screen" means *readable*, so the
  sticky block's own height counts as scrolled away too: it covers the top of
  the scrollport, and without subtracting it the anchor was the first line in
  the scrollport rather than the first line the user can see — enough for a
  fresh Cmd+F to anchor on, and land on, a match hidden behind the header. Under
  soft wrap the anchor stays 0,
  deliberately: pixels ÷ line-height counts visual rows there, and overshooting
  *past* what you were reading is a worse answer than starting at the top.

  **The anchor then follows each step** (`anchorAfterStep`), and only a step
  moves it. Growing a query walks forward from the anchor, which is right while
  the bar has just been opened and wrong the moment the user has walked the
  file: Enter four times to a match 800 lines down and then one more character
  of query would otherwise teleport them back to the first hit of the *original*
  search. Re-anchoring on the current match is what makes refining narrow in
  place, and it leaves the fresh-open behaviour above untouched. There is no
  longer a crossing between two modes to carry a match over (naru task 2743
  removed `carryFind` and `carriedOffset` with the edit mode): a file is
  searched in one string for as long as it is shown one way, and a rendered
  type's Preview has no find bar to carry anything from.

  **Cmd/Ctrl+F selects the query every time the bar comes up**, open or closed,
  because Cmd+F-then-type is the reflex the bar is for. On an already-open bar
  that is a `focus()` *and then* a `select()` — `select()` alone sets a range
  without moving focus, and the chord is deliberately allowed while the caret is
  in the code, so it left the next characters typed going into the file. On a
  fresh open it is an effect on `findOpen` rather than a call in `openFind`,
  since the input does not exist until React has rendered it: `closeFind` keeps
  the query, so the second Cmd/Ctrl+F re-mounts the box with the previous one in
  it, and `autoFocus` focuses without selecting — typing appended (`foofoobar`)
  instead of replacing.

  **The editor's text is LF-normalised where it is derived**
  (`normalizeNewlines`, `disk` in `ContentPane` — what the editor shows before
  there is a draft, and the `baseline` the first keystroke's draft starts from).
  CodeMirror holds line breaks as structure and reports every offset
  (`caretOffset`, `reveal`, the `matches` it paints) against the LF form of the
  text, so a draft seeded from the bytes on disk is not offset-for-offset the
  string the editor reports: in a CRLF file the selection and the reveal built
  from it would be one character per line early. (A `<textarea>`'s value was
  spec-defined to do the same, which is how the rule arrived; it outlived the
  textarea because the reason did.) Normalising once makes that impossible, and
  makes the dirty comparison honest as well; the trade is that saving a CRLF
  file writes LF, which is already what happened the moment the user typed
  anything — and only then: a CRLF file nobody types in has no draft, reads
  clean, and is never written. `CodeEditor` also normalises a `value` that still holds a `\r`
  before applying it, so the contract holds for a caller that did not.

  **Every button in the bar hands the caret back to the query box.** Otherwise
  clicking `Aa` or `↓` moves focus onto that button and the next Enter
  re-activates *it* — re-toggling the option, or stepping the same way whatever
  Shift says — while Escape is answered by nothing. **Closing the bar hands the
  caret on rather than dropping it**, for the same reason: the query box is
  unmounted while it holds focus, and a control that disappears focused leaves
  focus on `<body>`, so Tab restarts at the top of the page and Escape reads as
  having done nothing. Over the editor, it goes to the code with the last match
  still selected in it. Over a viewer there is no control to hand it to, so
  `.files-content` carries a `tabIndex={-1}` purely as that target (and
  `outline: none` with it — a ring traced around the whole pane would read as a
  control). Over a viewer Escape is also
  bound at the document level while the bar is up, since there is no editor
  there to route it (`docs/keyboard.md`).

  Find is offered only where offsets mean something: not for a binary or an
  image, not over a commit's diff, and **not for a markdown preview** — that
  pane is rendered prose, so the key is left to the browser's own find, which
  searches exactly what is painted. In Source markdown is text again and is
  findable.
- **A save moves the `baseline` and nothing else.** The tab reads clean
  (below) with the caret, the scroll and the find bar all still where they
  were — Cmd/Ctrl+S is the every-thirty-seconds reflex pressed mid-thought, and
  there is no other view for it to drop the user into. `save()` writes the text
  it captured when it was asked, so characters typed while the request is out
  stay unsaved rather than being marked clean; it does nothing over a buffer
  with nothing unsaved, and is refused while a change on disk is unanswered
  ("Changed on disk" below). The header's Save button is the same call.
- **Dirty tabs.** `isDirty` is `editing && draft !== baseline` — a
  `baseline` set by the first keystroke (the disk content the draft starts
  from), moved onto the saved text by a successful save and onto the disk's by
  "Keep mine" — **not** a diff against the fetched content, because only
  `ContentPane` has that response and the strip painting the dot is two
  components above it. `editing` kept its name but means only **"this path has
  a draft"** (naru task 2743): a file nobody has typed in has none, and a
  dropped draft (`NO_DRAFT` — a revert, a clean reload from disk) reads clean
  whatever text it left behind.

  A dirty tab wears a dot where its × goes, swapped back on hover or
  `:focus-within` in CSS alone — and shown *beside* the dot under
  `@media (hover: none)`, the same escape hatch the tree's `+` carries (task
  672), because the only touch route to a hidden × is to tap the label, which
  activates the tab, and Alt+W is not a phone answer. The dot is `aria-hidden`,
  so the state arrives
  in words through `tabLabel`/`closeLabel` on the two controls. Closing one
  **prompts** — `CloseConfirmBar`, the house inline two-step, never
  `window.confirm`. It answers Enter (its autofocused "keep editing") *and*
  Escape, which it binds on itself and stops from bubbling — the universal
  cancel was inert on the tab's one prompt, and nothing underneath (the find
  bar's document-level Escape) should also answer it. It is raised
  only when the close actually discards something:
  `needsCloseConfirm` says no for a clean tab and no for a dirty file the other
  pane still holds, and the *same call* decides on every render whether the bar
  stays up, so it self-clears when the file is saved underneath it or the tab is
  dragged away. **Hiding the bar is not clearing the state**, and both happen:
  `needsCloseConfirm` is not monotonic, so a `pendingClose` left armed behind a
  hidden bar re-mounts the prompt the moment the tab goes dirty again — and its
  autofocused "keep editing" button then pulls the caret out of the code
  mid-keystroke. `requestClose` is the only thing that arms it; a render-time
  check against the same predicate is the only thing that disarms it without an
  answer. That is the one exception to the "closing a tab silently
  discards its draft" rule stated in the tabs section above.

  **What discards a draft is closing its tab, and a page unload — nothing
  else** (naru task 2743). The tab's ×, a middle-click, Alt+W and the bulk
  closes all ask first (`requestClose`, `BulkCloseConfirmBar`). Leaving the
  Files tab and switching projects in the left nav used to drop every draft
  unprompted, a limit that was tolerable while a draft was something a user
  had entered a mode to make and is not now that it is the ordinary state of
  an open tab. There was never anywhere to put a prompt — the route has already
  moved by the time `FilesView` can know — so there is no prompt: `fileUi` is
  mirrored into `fileDrafts.ts` on every change (`stashDrafts`, one effect) and
  read back as the tab mounts or changes project (`restoreOpen` →
  `stashedDrafts`, filtered to the paths still open). In memory only, and keyed
  **by project**, because the paths inside are relative to one: the same
  `src/main.rs` in two projects never inherits the other's text. The
  `beforeunload` warning lives in that module for the same reason the drafts
  do — a reload while the Files tab is not on screen loses them just the same —
  and is armed by adding the listener and disarmed by removing it, exactly
  while some project holds a dirty draft, never by a flag inside a permanent
  handler (which would also disable the bfcache). A rename or delete of an open
  file, and an upload that replaces one, still drop its draft (their sections
  below).

**Keyboard is `docs/keyboard.md`'s**, including why the chords are `Alt`-based,
why `Cmd/Ctrl+W` is deliberately unbound, and the Escape precedence between the
find bar and the editor. The Scripts page's body box mounts the *same*
`CodeEditor` and therefore inherits the gutter, the editing keys and the
Escape-then-Tab hatch that keeps them from trapping focus in a form field —
one component, no fork, per that component's own doc — but has no status bar, no
find bar and no `onSave`, so it keeps the browser's own Cmd/Ctrl+S. That
inheritance is recorded on the other surface's doc too (`docs/scripts.md`),
since a maintainer editing the Scripts form reads that one first.

Nothing here is reachable by `scripts/files-check.sh` — it gates the API, and
this task added none. The gate is `npm --prefix frontend run test` over the
modules above, plus khora for anything needing a rendered tree, real focus
routing or a trusted keystroke (CLAUDE.md's standing split).

### Edit in place (naru task 2743)

There is no edit mode. A text file the server sent whole (`editable`:
`!is_binary && !truncated`) renders `CodeEditor` as its body from the first
paint — no Edit button, no Cancel, no End editing, and `LeaveEditConfirmBar`
is gone with the mode it guarded.

- **The draft is made by the first keystroke, not by opening.** Until then the
  path has no `FileUiState` draft at all and the editor shows `disk` (the
  fetched content, LF). `CodeEditor`'s `onChange` seeds it in an updater:
  `{ editing: true, draft, baseline: disk }`. That is what lets a file that is
  merely open follow the disk for free, and what keeps a CRLF file nobody
  touched from reading dirty.
- **The header** carries **Save** (disabled unless dirty; Cmd/Ctrl+S and
  Cmd/Ctrl+Enter in the editor are the same `save()`) and **Revert file**:
  drop the draft (`NO_DRAFT`) and re-read the disk. Over unsaved work Revert is
  the house two-step — `RevertConfirmBar`, "discard edits" red, "keep editing"
  autofocused, Escape the safe answer — and its armed state is cleared at
  render the moment the buffer is clean, for the reason `pendingClose`'s is.
- **Rendered types keep their preview.** Markdown, an HTML document, a
  delimited file and an SVG (`renderable`, decided by what the file *is*, never
  by what its text currently parses to — or typing in a `.csv` would flip the
  pane to a table mid-word) open as before, with a header toggle named for
  where it goes: **Source** is the live editor, **Preview** the rendered view.
  The choice is `FileUiState.source`, per path, so it survives a tab switch.
  The preview renders the draft once there is one (`viewText`); an SVG's is the
  raw route, so it shows the last save.
- **Read-only stays read-only.** A binary, an image, media and a truncated file
  never mount an editor; the too-large notice ("Large files" below) and
  "Binary file — cannot display." say why, and Download is still there. The one bend: `editable`
  stays true while a draft is dirty, so a file that grows past the cap on disk
  under unsaved work does not hide that work.
- **The editor takes the caret only when asked.** `CodeEditor` is mounted with
  `autoFocus={false}`; `FilesView`'s `focusEditor(path)` raises a `focusReq`
  on a tree click, a tab click, Alt+`[` / Alt+`]` and a created file, and the
  pane showing that path focuses once per request (`focusSeq`; taking the caret
  calls `onFocusTaken`, which clears the request, so a later remount of the
  file or a click on that pane's own find bar is not answered by the caret
  jumping into the code). Never on a page load (the bare `a` / `hjkl` shortcuts must not
  type into a restored file), never for a search-result landing (the caret
  stays with the panel), and never on the phone tier, where focusing the editor
  raises the soft keyboard over the file that was just opened.
- **History** no longer excludes the editor: the commit list sits beside it,
  and a picked commit's diff takes its place.

### Changed on disk (naru task 2743)

Until this task the watch stream refetched tree levels only, and an open file
was re-read on window focus alone — into `data`, which a draft then silently
ignored and the next save overwrote. Now a change line reaches the open files
(`changed` → `refetch()`, not a new fetch key, which would blank the pane and
remount the editor), and **every** read of the file is reconciled against the
draft.

- `reconcile(disk, saves)` runs inside the `useFetch` load callback, so it sees
  each response whether or not `useFetch` then drops it as identical. It
  decides **in an `onUi` updater**, against the latest state — a keystroke may
  have landed since the render that started the request — by asking
  `fileDirty.ts::diskChange(prev, disk)`, and records the disk it saw in
  `FileUiState.seenDisk`:
  - `none` — no draft, or the disk still holds the `baseline`.
  - `reload` — the draft is clean (or already says what the disk does): it is
    dropped (`NO_DRAFT`), the pane shows the disk, and `CodeEditor` applies the
    new `value` as one contiguous replacement outside its undo history, so the
    caret maps through it rather than jumping.
  - `conflict` — the disk moved under unsaved work. **Never resolved
    silently.**
- The **"<name> changed on disk."** bar is *derived* (`diskChange(ui,
  ui.seenDisk) === 'conflict'`), so it clears itself by any route that
  resolves it. **Reload (discard my edits)** drops the draft and re-reads;
  **Keep mine** moves `baseline` onto `seenDisk` — the draft is now measured
  against, and its next save overwrites, the disk's version. Neither button is
  autofocused: the bar arrives unasked, mid-typing. `save()` is refused with
  an inline message until one is pressed.
- **The reconcile state is the path's, not the pane's.** `seenDisk` and
  `saves` (how many saves this path has completed) live in `FileUiState`
  beside the draft, so both halves of a split showing the same file agree on
  what the disk holds and show the same bar. `save()` writes `{ baseline:
  saved, seenDisk: saved, saves: prev.saves + 1 }` in one update, a beat
  before its own refetch lands.
- A stale response is ignored in two places. The pane's one `live` ref
  (`{ alive, key, saves }`) is sampled when a request sets out: a response for
  an unmounted pane, or for a fetch key the pane has since left (an
  upload-replace bumping `reload`), is never reconciled. And the updater
  returns `null` when `prev.saves !== saves` — a read that set out before the
  latest save, from either pane, describes a disk that no longer exists, and
  would otherwise drop the just-saved buffer or raise a conflict against
  itself.
- **Reads are ordered.** Window focus, the watch stream, the poll and a save's
  refetch can overlap and land out of order; a response that set out before
  one already applied (`loads`: `started`/`landed`) is neither reconciled — it
  could retract a conflict the newer read raised — nor shown: it resolves to
  the newer response.
- **The open file is polled as well as watched** (`OPEN_FILE_POLL_MS`, 3s,
  `useFetch`'s `pollMs`: identical reads change nothing, a hidden tab does not
  poll). The stream is what makes a change show at once, but on macOS a single
  in-place write was measured arriving seconds late or folded into the next
  one, and "reload it, or tell me it changed" has to hold either way. The
  cause was a saturated `fseventsd`, not the watcher (naru tasks 2799, 2791):
  notify already asks FSEvents for latency 0 with `NoDefer`, and on a healthy
  Mac every single write gets its line about 0.5s later
  (`in_place_modify_of_existing_file_yields_an_event`). The poll stays because
  Naru cannot keep `fseventsd` healthy, and a stale editor is the worse
  failure.
- **A save looks before it writes.** `save()` re-reads the file first and, if
  the disk is neither the `baseline` nor the text being saved, records it as
  `seenDisk` and stops with the bar up — a change the stream and the poll have
  not delivered yet is still not overwritten. (A check, not a lock: the server
  has no precondition on the write, so a change landing between the read and
  the `PATCH` is still lost.) A save with nothing to write is skipped.
- **Undoing back to nothing drops the draft.** `onChange` asks `diskChange`
  about the state it is about to write: a draft that comes back to its
  baseline while an unanswered change is on disk is dropped like any clean
  one, so the pane never sits on old text with Save disabled.
- A **failed** re-read (404: deleted underneath) is shown inline above the
  body, over whatever is already on screen — it used to replace the pane,
  which would hide the draft. A save then fails the same way (404, or 422 too
  large), inline in `saveError`, and the draft stays in the editor. The same
  holds with nothing on screen yet: a tab switched back to after its file was
  deleted mounts with no data and a failing read, and shows the draft, still
  editable, under the error.
- **An upload that replaces an open file** drops its draft (the person chose
  the upload); the Replace prompt says "Its unsaved edits will be discarded."
  when that path is dirty.

### Replace (naru task 2743)

The find bar gains a **regex toggle** (`.*`, off by default — the scan stays
literal until the user says the query is a pattern) and, over the editor only,
a **replace row**, opened by the bar's Replace toggle or Cmd/Ctrl+Alt+F
(`docs/keyboard.md`). All of it is decided in `fileFind.ts`; `FindBar` stays
presentational.

- **Regex find** (`findRegexMatches`): `gm`, plus `i` unless Match case; the
  whole-word rule is the literal scan's, asked of the matched text; an empty
  match (`a*` between letters, a bare `^`) is skipped, which is also what
  keeps the scan moving; the same 2000 cap. An invalid pattern is reported
  (`FindResult.error`), never thrown, and the counter reads "Invalid regex".
- **Replace** (Enter in the replace box) replaces the current match and steps
  to the next — found in the text as it is *after* the edit, from just past
  what was put in, so a replacement that itself matches is not replaced again.
  The match is looked up among the real matches rather than trusted
  (`replaceEdits`'s `only`), so a stale one replaces nothing.
- **Replace all** replaces **every** match, past the 2000 the bar will
  highlight: that cap exists for the highlight DOM and has no bearing on
  rewriting a string, and stopping at it would leave a file half-changed
  behind a button that said "all". The row then says the exact count
  ("Replaced 5312"), or "Nothing to replace".
- **One undo step.** The edits go to the editor as one transaction
  (`CodeEditorHandle.applyEdits`), annotated `isolateHistory.of('full')` so a
  keystroke typed straight after cannot join it. It is the editor's own edit,
  so it reports through `onChange` and the other pane of a split sees it.
- **`$1`..`$99`, `$&`, `$$`** are filled from each match's own groups
  (`expandReplacement`) in regex mode only; a number naming no group is left as
  typed. In literal mode the replacement is verbatim, dollars included. An
  empty replacement deletes.
- **Hidden in a read-only view** (`replace={null}`): a truncated file's find
  bar has no Replace toggle and the chord does nothing there.

### Large files (naru task 2803)

Two caps in `core/files.rs`, because they bound different things:

- **`FILE_CONTENT_CAP`, 256 KiB** — what is only *looked at*: the bytes a
  project search reads per file, and the read-only view of a file too big to
  edit. It is the original Files tab cap (one huge file must not balloon the
  JSON a browser renders, `git.rs`'s `DIFF_CAP` precedent) and both of those
  behave as they always did.
- **`FILE_EDIT_CAP`, 5 MiB** — the largest text file `read_file` sends whole,
  so the largest that opens in the editor and that `write_file` accepts back.
  The content PATCH has its own body limit (`FILES_CONTENT_BODY_LIMIT`, twice
  the cap plus 1 MiB for JSON escaping) because axum's default is 2 MiB.

A file past `FILE_EDIT_CAP` is `truncated`: its first 256 KiB, read-only, with
the notice `Too large to edit here (5 MB limit). This is the start of the
file, read-only; Download saves all of it.` under the header
(`fileLimit.ts::tooLargeNotice`, fed `FileContentView.edit_limit`, so the
number shown is the number enforced). `write_file` refuses any write to such a
file whatever the content, so a truncated view can never be saved over the
file it came from (`write_file_never_writes_back_a_truncated_view`).

**Highlighting stops at 2 MiB.** `editorLanguage.ts::highlightsAt`: a document
longer than `HIGHLIGHT_MAX_CHARS` is edited as plain text. Everything else
about the editor is unchanged.

Both numbers are measured, not guessed. Headless Chrome on the dev serve,
real Rust source cut to size, 30 inserted characters per position, time from
the insert until the main thread is idle again (two zero-delay timers later),
median / 90th percentile in ms. The machine was under load, so the floor is
the small file's own figure, about 20–30 ms:

| Size | Start | Middle | End |
| --- | --- | --- | --- |
| 20 KB | 31 / 44 | 32 / 51 | 31 / 45 |
| 0.5 MB | 21 / 42 | 23 / 45 | 21 / 42 |
| 1 MB | 19 / 42 | 16 / 37 | 16 / 42 |
| 2 MB | 22 / 59 | 18 / 45 | 25 / 48 |
| 3 MB | 31 / 59 | 31 / 48 | 51 / 72 |
| 4 MB | 32 / 52 | 29 / 54 | 53 / 137 |
| 5 MB | 34 / 55 | 37 / 70 | 57 / 139 |
| 5 MB, plain | 38 / 55 | 35 / 61 | 37 / 59 |
| 8 MB | 50 / 82 | 48 / 73 | 69 / 170 |
| 8 MB, plain | 52 / 71 | 46 / 70 | 50 / 71 |

So: up to 2 MB typing is at the floor; from 3 MB the grammar costs about
20 ms a key near the end of the file (and the colours there arrive seconds
late — 2.5 s at 2 MB, 6.4 s at 5 MB, never within 30 s at 8 MB), which is why
highlighting stops at 2 MiB; plain text is still within ~10 ms of the floor
at 5 MB and twice the floor at 8 MB, which is why the cap is 5 MiB. Open is
0.1–0.2 s and a save under 1 s at 5 MB, byte-exact apart from the edit.
**Markdown previews stop at 1 MiB.** The preview is one synchronous render
of the whole text (1.5 s measured at 1.8 MB), so a markdown file longer than
`fileLimit.ts::PREVIEW_MAX_CHARS` on disk is not `renderable`: it opens in
the editor like any other text file, with no Preview toggle. HTML (an
iframe `srcDoc`) and delimited files (1000 rendered rows) are unaffected.

Known cost at size that was left alone: the find bar recounts on every query
keystroke (about 0.5 s at 5 MB in the same loaded harness).

### Go to line (naru task 2743)

Ctrl+G, or a click on the status bar's `Ln, Col` readout (now a button), swaps
the readout for a small prompt taking `line` or `line:column` (a comma works
too). Enter jumps — `goToLine.ts::goToOffset`, then the editor's `reveal` and
`focus` — and input that is not a position leaves the prompt up to be
corrected; Escape hands the caret back to the code; a click away just closes
it. Positions are **clamped, not refused**: line 0 is line 1, a line past the
end is the last line, and a column past the end of its line is the end of that
line, never the start of the next. Only over the editor: a viewer has no
caret to move.

## The watch stream (naru task 1875)

`GET /api/projects/{id}/files/watch` — an `application/x-ndjson` stream
(`Cache-Control: no-store`, `nosniff`, the `run_script_stream` shape) telling
the page when the tree on disk changed, so it refetches instead of waiting for
the 5s cache or a window focus.

- Lines: `{"type":"ready"}` at once; then `{"type":"change","dirs":[...]|null}`
  per debounced burst (400ms; `dirs` are root-relative, `""` = the root level,
  `null` = refetch every loaded level, also sent for a broadcast lag or past
  100 directories); and `{"type":"ping"}` every 15s.
- Open files hear it too (naru task 2743): `FilesView` hands each change line
  to the mounted `ContentPane`s as `changed`, and one whose file's directory is
  in `dirs` (or `dirs` is `null`) re-reads its content — "Changed on disk"
  above. The route itself is unchanged.
- Ignore list: `files::EXCLUDED_DIRS` — a write under `target/`,
  `node_modules/`, `.git/` etc. produces no line.
- Teardown: the heartbeat is load-bearing. hyper only notices a vanished client
  when a write fails, so without the ping a closed tab would keep its OS
  watcher alive; with it the `Subscription` (and, when it was the last, the
  watcher in `core::files_watch`) is dropped within about 15s of a disconnect.
- Cache eviction: every `files_tree_cache` entry whose root is this project's
  `local_path` (all levels) is removed *before* a change line is forwarded, so
  the page's immediate refetch misses the 5s cache.
- Gate: the standard `guard` only, like the tree it announces (a GET; the
  Content-Type gate does not apply), reachable in default mode and under
  `--lan`. No `local_path` or a dead folder is 404 `not_found`; a watcher that
  cannot start is 503 `unavailable`. Gate: `scripts/files-check.sh` section 8.

## Project-wide search (task 813)

`Cmd/Ctrl+Shift+F` — every match of a literal query across the project's tree,
grouped by file, in a panel that takes the **tree pane's** place. Clicking a
result opens the file and shows the line.

This is the one slice since task 327 that is not frontend-only: the browser has
no tree to walk, so the search is a route and a `core::files` function, with
one pure module and the panel on top of them.

### The route

`GET /api/projects/{id}/files/search?q=<literal>[&case=true][&word=true]` →
`ProjectFileSearch` via `files::search_files`. A **fourth** read route rather
than a mode of the tree listing: that one answers "what is in this directory"
out of a 5s cache keyed on the directory, and a search is keyed on a query
nobody repeats — so nothing is cached here, like the content and diff reads.

- The `?q=` contract mirrors the content route's `?path=`: missing, empty, or
  longer than `files::MAX_SEARCH_QUERY` (200 characters) is 422 `validation`.
  No `local_path`, a dead folder, or a root that no longer resolves is 404
  `not_found` — the content route's collapse, *not* `ProjectFileTree`'s
  three-rung ladder, because a search is a request about a specific root rather
  than a description of the project's state. A query that simply matches
  nothing is a **200 with an empty `files`**: a state, not a failure, the same
  way an empty commit list is on the Git tab.
- Gate: the standard `guard` only, like the tree, content, download and raw
  reads beside it. It executes nothing, and the Content-Type gate does not fire
  on a GET. `spawn_blocking`, because it is a filesystem walk.
- **A literal scan, never a `RegExp`** — `fileFind.ts`'s rule, for its reason: a
  query is a user's typing, not a pattern language. The two options are the same
  two the find bar offers, with the same rules implemented the same way: case
  folded **per character** (a lowercased copy of a line is not
  character-for-character the line the snippet is cut out of), and whole-word
  demanding a boundary only on the sides the query itself ends in a word
  character (so `(x` still finds `f(x)`), against the same ASCII word set.

### What it reads is exactly what the tab can show

That correspondence is the reason this is not a `grep` shell-out, and every
piece of it is a reuse rather than a parallel rule:

- The walk is `tree_level`'s, applied recursively — `EXCLUDED_DIRS` skipped by
  name, directories before files alphabetically, and **symlinks never followed**
  (one rule covering escape and cycle at once). No result can name a path the
  tree would not list.
- A file is opened through the same `FILE_CONTENT_CAP`-bounded read and the same
  extension/NUL binary rules `read_file` applies. So a hit's **line number
  always exists in the viewer that opens next**, and binary bytes are never
  scanned or quoted.
- `root` is resolved once through `safe_path` and every descendant is reached by
  walking real directory entries from there — there is no request path to
  traverse with, and nothing outside `local_path` is ever opened.

Four caps bound the answer and the work, and hitting any of them sets
`truncated` on the result (the per-file one sets it on that file too, which is
what its `12+` count means): 50 matches per file, 200 files, 1,000 matches
total, and 20,000 files *opened* — the first three bound the response and the
DOM built from it, the fourth bounds a query that matches nothing in a huge
tree. The panel says `+` rather than claiming the project holds exactly this
many; an exhaustive answer for one file is the in-file bar, which has its own,
larger cap.

### Snippets carry no offsets

`FileSearchMatch` is `{line, text}` and nothing else. `text` is shaped
server-side — leading indentation dropped, windowed around the match
(40 characters of lead-in, 240 long), `…` marking either cut — and the panel
re-runs the **same literal scan** over it to paint the highlight
(`fileSearch.ts::snippetSegments`, delegating to `fileFind.ts`).

That is deliberate: a char offset computed in Rust is not a UTF-16 offset in JS,
and this side already owns the identical scan. When the two do disagree — a
snippet windowed through the middle of a match, a case-folding difference at the
edges — the cost is a row painted **without** a highlight, never a row pointing
somewhere wrong. Same posture as the find layer: the worst an overlay bug can do
is misplace a background.

### The panel

`SearchPanel` in `FilesView.tsx`, rendered **in place of** `.files-tree` inside
`.files-tree-pane`. That is the whole layout decision: it inherits the pane's
drag-width, collapse, resize handle and phone-tier stack (tasks 671/559) with no
new rule, and it leaves the file it points into fully visible beside it —
reading a result *is* reading the file. The tree is unmounted while it is up, so
the two can never scroll past each other in one column; reopening costs nothing,
since `childrenCache` outlives the swap.

- **The search runs on submit, not per keystroke.** Every other query box in
  this tab searches a string already in memory; this one is a filesystem walk of
  the whole project, and one request per character would have the server reading
  every file under `local_path` five times for `needle`. Enter sends it, a
  toggle re-sends it (a deliberate re-ask of the same question, and only once
  there is a result to re-ask), and the summary line says `Press Enter to
  search` before the first one.
- **The result carries the query it was found with** (`SearchRun`), so rows stay
  highlighted against *that* query while a new one is being typed over it.
- A stale response is dropped by a sequence number: a walk is slow enough that
  the answer to an older question can land after a newer one, and overwriting
  the new with the old is the classic version of this bug. The same counter is
  bumped on a project change, so an in-flight walk of project A can never land
  in project B.
- Nothing is persisted or deep-linked — no `localStorage`, no URL hash, no
  server state. Component lifetime, like the find bar one file down, and reset
  wholesale on a project change.

### Clicking a result: a landing, not a scroll

A click opens the file exactly as a tree click does (`fileTabs.ts::openFile`
through the existing `commit()`), and hands the pane that gets it a
`SearchLanding` — `{seq, path, line, query, caseSensitive, wholeWord}`.

The pane turns that into an **ordinary find**: the line becomes an anchor
(`offsetForLine`, the same function the status bar counts with) and the query
becomes the query, so `matchIndexFrom` picks the match and task 809's whole
reveal machinery shows it — correct in the viewer *and* the editor, wrap on *and* off,
with no second scroll rule. The reader also arrives with the in-file bar open on
that query, able to keep stepping through the file, which is the next thing they
want and would otherwise be a second `Cmd/Ctrl+F`.

Three details are load-bearing:

- **The find state is derived, not assigned.** `ContentPane` computes
  `find` as "the landing's, while one is active; otherwise the stored state",
  and every write to the bar (`setFind`) records the landing as consumed. So
  "take over from the panel" is one condition rather than an effect racing the
  first paint — and clicking the *same* result twice lands twice, because a
  fresh `seq` is simply not the consumed one. An effect would have painted the
  top of the file first and jumped a frame later, and would have needed its own
  answer to the second-click question.
- **The bar does not take the caret on a landing** (`FindState.autoFocus`,
  `FindBar`'s `takeFocus`). Focus belongs to the panel the reader is still
  clicking through; every way a *user* opens the bar still focuses and selects
  it.
- **The landing goes to whichever pane holds that path**, not to a chosen side.
  The same file can be open in both panes of a split, and both should show the
  line that was clicked.
- **The reveal is marked done when the match arrives, not when it is
  attempted** — and this one was found live. A *step* is armed by a call and
  lands on a pane that is already laid out; a landing is armed by a render of a
  pane that is usually still mounting, and on a large file (`src/api.rs`, 6,800
  lines) that first pass measured a layout the browser had not settled: the
  scroll was issued and nothing moved, leaving the counter reading `3 of 30`
  over the top of the file — the "counter stepped, view sat still" failure this
  whole reveal exists to prevent. So the effect re-measures after scrolling and
  only consumes the landing once the mark is inside the readable band,
  retrying on the next render otherwise, bounded by `MAX_LANDING_REVEALS` so a
  match the band can never contain cannot re-scroll indefinitely.

**A markdown file's preview is the one result that opens without landing** —
it has no offsets once rendered as prose, which is exactly why `findable` is
false there, and there the click is simply "open this file" (the browser's own
find still works on what is painted). Being a *condition* on the derivation
rather than a discard, it resolves itself the moment there is something to point
at: switching that file to Source makes it findable, and the landing lands.

### Gates

`scripts/files-check.sh` section 5 covers the route: hits grouped by file over a
seeded tree where an excluded directory and a NUL-carrying file hold the query
too (both absent from the result, skipped server-side rather than filtered by a
client), the snippet's dropped indentation, both option toggles, a miss as a
200, and the whole `?q=` contract — plus, in **both** serve modes, that search
is reachable while the PATCH write keeps its gate. `core::files::search_files`
has unit tests for the walk, the caps, the snippet window and the symlink
refusal; `fileSearch.test.ts` covers the summary, the query gate and the
snippet highlighting; `keyboardScope.test.ts` covers the `'search'` chord.
Everything else — the panel's focus routing, the landing's reveal — is khora's,
per CLAUDE.md's standing split.

## Go to file (naru task 2744)

`Cmd/Ctrl+P`, or the **⇢** button beside the search toggle on the tree's header
rail — open a file by typing part of its name, the way an editor's quick open
does, instead of clicking down the tree.

### The route

`GET /api/projects/{id}/files/names` → `ProjectFileNames { paths, truncated }`:
every file under `local_path` by root-relative path, in walk order. A read on
the standard guard only, like every other GET on this tab. No `local_path`, a
dead folder or an unknown project is 404 `not_found`, the search route's rule.

It is `core::files::list_file_names`, and its walk **is** the search's:
`walk_files` (the old `search_dir`, turned into a visitor both callers share),
so `EXCLUDED_DIRS` are skipped at any depth, symlinks are never followed or
listed, and the root goes through `safe_path` once — a name in the box is always
a file the tree could show. Nothing is opened; a binary file or an image is a
name like any other, and opens in its own viewer. One cap, `MAX_NAME_FILES` =
50,000: the walk counts only files and stops at the first one past the cap, so
it bounds the work and the response together, and sets `truncated`.

### Filtering is client-side, over one list per open

The server walks once each time the box opens; every keystroke after that is
ranked in memory by `quickOpen.ts`. A per-keystroke query would repeat the same
walk per keystroke, since what costs is reading directories, not comparing
names — whereas ranking 50,000 short strings is milliseconds in the browser. On
this repo (1,683 files once `target/` and `node_modules/` are excluded) the
route answered in 83 ms cold and about 10 ms warm, 71 KB of JSON (measured
2026-11-12 against the dev serve).

The previous listing stays on screen while the next one is fetched, so a reopen
is instant, and a sequence counter drops a listing that lands after a newer
request — the search panel's rule.

### Ranking

`rankPaths` (`quickOpen.ts`, unit-tested): exact file name, then file-name
prefix, then the query's characters in order through the file name, then in
order through the whole path; within a tier the shorter path wins, then string
order. Case-insensitive unless the query has an uppercase letter (smart case);
whitespace in the query is ignored. At most 100 rows.

With nothing typed the box lists the recently opened files (most recent first,
remembered per project in `localStorage` as `naru-recent-files`, the last 20),
then any other open tab, then the rest of the project in walk order. A
remembered path a complete listing no longer holds drops out unless it is open.

### The box

The command palette's own classes and backdrop (`.command-palette*`), so it
looks like the palette and every other shortcut stands down under it. The file
name reads first with its folder dimmed after it. Up/Down move, **Enter** opens
in the focused pane, **Cmd/Ctrl+Enter** (or Cmd/Ctrl+click) opens beside it
(`fileTabs.ts::openFileBeside`: the other pane of a split, or a new split when
the content area is wide enough — otherwise the focused pane), **Escape** or a
backdrop click closes it and hands the caret back to whatever had it (the
editor, the find bar, the tree). Opening a file expands its folders in the tree
(each level loaded as a click would) but does not scroll the tree.

The listing can be older than the disk, so a pick reads the file first: one
deleted since is a message in the box ("… no longer exists"), and its row drops
out — never a tab that cannot load. A truncated listing says so in the box.

A project with no `local_path` or a dead folder shows the placeholders, which
have no button, and Cmd/Ctrl+P is left to the browser there. Phone tier: the
box is pinned near the top and at most 45vh tall, so it stays above the soft
keyboard, and its rows are 44px.

### Gates

`core::files` unit tests (excluded dirs absent, symlinks not followed, the cap
and `truncated`, a dead root is `None`) and an `api.rs` test for the handler;
`scripts/files-check.sh` section 5b (and the route reachable in both serve
modes); `quickOpen.test.ts` for ranking and the empty-query order;
`fileTabs.test.ts` for `openFileBeside`; `keyboardScope.test.ts` for the
`'open'` chord.

## Renaming and deleting an entry (task 877)

The tab's third and fourth writes, and its first destructive one: a `✎` and a
`⨯` on every tree row, renaming or destroying that entry — **file or folder
alike**.
`core::files` gains `rename_path` and `delete_path`, the API one route carrying
two verbs, and `fileTabs.ts` two pure subtree transitions. No new ts-rs type —
both writes echo the existing `FileTreeEntry`, the same object `tree_level`
already hands the row that was clicked — no migration, no `Store` method, and
**no CLI surface**: an agent in a terminal has `mv` and `rm`, which is the same
reason this tab has never had a CLI twin.

- `pub fn rename_path(root: &str, rel: &str, new_name: &str) ->
  Result<FileTreeEntry, RenamePathError>` renames the entry at `rel` to
  `new_name`, answering the entry it *became*: the new name, the new relative
  path, and the `is_dir` `tree_level` would list it with.
- `pub fn delete_path(root: &str, rel: &str) -> Result<FileTreeEntry,
  DeletePathError>` destroys it, answering the entry it *was*.
- Both share a private front half — `resolve_entry` turning `rel` into a
  `ResolvedEntry { parent, target, parent_rel, name, is_dir }`, `single_component`
  (`create_file`'s final-component rules as a named function, because a rename
  holds **both** names to them), `entry_path` rebuilding the `{parent}/{name}`
  shape the tree's rows carry,
  and an `EntryError` with the two variants both writes share, `From`-mapped onto
  each public enum. `RenamePathError` is `create_file`'s three-way split
  (`NotFound`/`Validation(reason)`/`Conflict`); `DeletePathError` is
  `write_file`'s two-way one, since a delete has no destination to collide with.

### The containment story

**The PARENT is resolved through `safe_path` and the target never is** —
`create_file`'s rule, and here it is load-bearing for a *second* reason.

The first is the one `create_file` already documents above: `safe_path`
canonicalizes, so it answers `None` for a path that does not exist, and relaxing
that is not available because `read_file`/`write_file`/`tree_level` rely on it.

The second is specific to these two writes: canonicalizing **follows symlinks**.
Resolving the target through `safe_path` would turn "rename this symlink" into
"rename what it points at" and "delete this symlink" into "delete the file at the
other end" — and for any link pointing outside `root` it would answer `None`
outright, i.e. refuse the very symlinks `tree_level` happily lists as file
leaves. The row a user can see would be the one row they could not act on, and
the ones that did work would act somewhere else. So `rel` is split on its
last `/`, the parent is resolved with `safe_path` and required to be a directory,
and the final component is held to `single_component`'s rules (trim, no empty,
not `.`/`..`, no `/`, `\` or NUL) — which is exactly what makes
`parent.join(name)` provably stay inside `parent`. One chokepoint, one
containment rule, no second path-resolution model. (`core::files`' unit tests
pin this from both ends: `safe_path(root, "link.txt")` is asserted to be `None`
for an escaping symlink *and* `delete_path` is asserted to unlink it by name with
its target's bytes untouched.)

`is_dir` comes from `symlink_metadata().file_type()`, so a symlinked directory is
a file leaf — `tree_level`'s classification, which is what makes the echoed entry
match the row it came from rather than describing something the tree never
showed.

### Rename is within one directory, and that is enforceable

`new_name` is a **name, never a path**. A rename therefore cannot move anything,
and the promise is enforced by `single_component` rather than merely intended: a
`sub/x.txt`, a `../x.txt` or a bare `..` is `Validation` and nothing touches
disk. Moving an entry is a separate write with its own route and its own containment
argument ("Moving an entry and creating a folder" below); it was not added by
loosening this check.

Three more decisions:

- **The root itself is `Validation`.** `rel` that is empty, whitespace-only or
  `.` names the project folder, which is not an entry of its own tree; neither
  write may rename or destroy it. This is the one refusal that is not about
  containment, and it is `Validation` rather than `NotFound` because the path
  resolves perfectly well — it just isn't a row.
- **A dangling symlink is a real entry**, tested with `symlink_metadata()` and
  never `exists()` — `create_file`'s rule, on both sides here: it is how the
  source is found, and how a taken destination is detected. Renaming an entry
  onto its own name is therefore `Conflict` too, which is the honest answer:
  nothing to do, and the caller asked for a rename.
- **A directory delete is recursive** (`fs::remove_dir_all`), and that is the
  intent rather than a convenience. The affordance is "delete this folder" on a
  tree row; refusing a non-empty one would make the only route to an empty folder
  deleting every descendant a row at a time. Everything else — a file, a symlink
  of any kind — is `fs::remove_file`, so a link is unlinked as the *name* it is.
- **The echo is captured BEFORE the removal.** That is CLAUDE.md's
  delete-echo-as-recovery-transcript precedent, the thing that substitutes for
  the confirmation prompt Naru deliberately does not have anywhere else; the
  bytes are gone, but the transcript still names exactly what was destroyed and
  whether it was a folder.

### The routes

`PATCH /api/projects/{id}/files/entry` (body `{path, name}`) and
`DELETE /api/projects/{id}/files/entry?path=<rel>`, both echoing the
`FileTreeEntry`.

- **A fifth route on `/entry`, not a mode of `/files/content`.** A tree entry is
  a file **or** a directory, while everything on the content path is
  file-content-shaped: its GET reads bytes, its PATCH writes them, its POST
  creates a file to put bytes in. Renaming a folder has no content in it
  anywhere, and hanging it off that path would mean a route whose response type
  depends on which body it was handed.
- **Error mapping is `create_project_file`'s**, unchanged: `NotFound` → 404
  `not_found` `file not found: <path>` (the parent doesn't resolve, isn't a
  directory, the entry is missing, or the `fs` call failed — plus the
  no-`local_path`/dead-folder rung every route on this tab shares),
  `Validation(reason)` → 422 `validation` carrying the reason verbatim,
  `Conflict` → 409 `conflict` `already exists: <name>`. The delete adds one 422
  of its own for a missing or empty `?path=`, the content GET's contract.
- **`DELETE` carrying its path in the query is still inside the CSRF gate.**
  `DELETE` is in the global Content-Type gate's method set, so a caller still has
  to send `Content-Type: application/json` — exactly as for every other delete in
  this API, and the reason a body-less delete is not a hole. The query string is
  a *shape* choice (there is nothing to send but one path, and the content GET
  already names a path that way), not an exit from the gate.
- **Gate: `require_agent_access`, the same one the content writes use.** Not the
  plain `guard` the reads use. The
  reasoning is the content PATCH's, verbatim: these bytes live under a project's
  `local_path`, so touching them is code-execution-adjacent, and a peer who can
  already overwrite a file in that folder gains nothing new from being able to
  rename or remove one. Reusing that gate is the coherent choice, not a looser
  one — and the *pairing* (`require_agent_access` + Content-Type) is what
  `files-check.sh` asserts per mode, since that is what could drift apart.
- **Both writes evict the `files_tree_cache` entry for the affected level.**
  `create_project_file`'s inline eviction is now a shared
  `evict_files_tree_level(state, root, rel)` — key `(local_path, parent_rel)`,
  `""` for the root — called by all three. It is a **requirement, not a nicety**:
  the cache has a 5s TTL and the client refetches that level the moment the write
  returns, so leaving the entry in place would paint a tree still listing a name
  that no longer exists (or still missing one that now does). Only the one key is
  dropped, since nothing about any other level changed. Renaming or deleting a
  *directory* does leave cached entries filed under its old relative path, and
  that is deliberately not swept: they name a level no client can ask for again,
  and they expire on the same TTL.

### The tree's controls

- **Two buttons on every row**, `✎` and `⨯`, unlike `+` — which only a directory
  can hold, because only a directory is something to create *into*. They wear
  `.files-tree-add` rather than copying it: the same chromeless glyph and the
  same reveal rules (`:hover` on the row, `:focus-visible` on the button, and
  always up under `@media (hover: none)`, where there is no hover to reveal them
  with), with one new rule for the file row's hover and one `.files-tree-danger`
  giving the delete a red hover — the tree's only destructive control. Both
  `stopPropagation()`, since a row's own click selects a file or toggles a
  folder.
- **The rename input stands in place of the row's label**, not on a row of its
  own: a rename is an edit *of that name*, and a box anywhere else would leave
  the old name on screen beside the new one. It is prefilled with the current
  name and opens with the **basename preselected** (`setSelectionRange(0, …)` up
  to the last `.`), so the common case — retype the name, keep the extension — is
  one gesture. Focus and selection are set from an effect rather than the `ref`
  callback, which fires on every keystroke and would eat the caret. Enter
  submits, Escape and blur cancel, and it is never `disabled` while the request
  is in flight — the naming row's rules exactly, for the naming row's reason (the
  browser blurs a control it disables, and blur cancels). On a *directory* row it
  shares the line with the ▸/▾ toggle, so it gives that 1.25rem up; the row clips
  its overflow, which would otherwise eat the box's own right-hand edge.
- **The delete prompt is the app's second inline two-step**, never
  `window.confirm` — the same call `CloseConfirmBar` makes one pane over, and it
  earns one for the same reason that one did: the click destroys work
  irrecoverably, with no undo, no trash and (for a folder) recursively. So the
  wording says that outright — `Delete <name> and everything in it?` for a
  directory, `Delete <name>?` for anything else — rather than asking a bare
  yes/no. It reuses `.confirm-delete`'s classes, so the pair matches every other
  two-step in the app: the destructive answer red, the **safe** one autofocused,
  so Enter resolves harmlessly and the keyboard has a route back out. Escape
  cancels and is stopped from bubbling, since the tree's own key handling is not
  what should answer this. Its `<li>` (`.files-tree-confirm`) relaxes the tree
  row's `nowrap`/`overflow: hidden`, which would clip the buttons, and drops the
  row hover — it is a prompt, not a row a click does something with.
- **One `TreeAction` slot makes "at most one inline row open at a time" true by
  construction.** `TreeCreate` (task 672's `{parent, error, busy, …}`) became a
  discriminated `TreeAction` — `{kind: 'create', parent}` |
  `{kind: 'rename', path, name, isDir}` | `{kind: 'delete', …}` — held in one
  `treeAction` state field beside the one shared `error` and `busy`. Three flags
  or a map would allow two prompts fighting over the same strip of pixels;
  opening any one is a write of this whole field through a single
  `openTreeAction()`, which closes whatever was there and clears its message.
  `TreeOps` threads that field, the shared message and every callback down as one
  object rather than a dozen props. `newFile.ts`
  is shared by create and rename unchanged — a rename asks exactly
  `newFilePath`'s question ("this entry's parent + one component → a path"), so
  an obviously bad name is an instant inline message and fires no request, with
  the server still authoritative and its 404/422/409 landing in the same slot. A
  name equal to the current one is a **plain cancel**, not a request: it would be
  a no-op at best and a spurious 409 at worst.
- **After either write** the affected level is re-read (`reloadLevel` — the
  root through the tab's own loader, anything deeper through `loadDir`, both
  seeing the change because the handler already evicted the server's cache
  entry), and a *directory* write additionally re-keys the frontend's own two
  path-keyed structures: `childrenCache` entries at or under the old path are
  dropped (nothing will ask for that level again), and on a rename `expanded` is
  rewritten onto the new prefix, so a folder the user had open stays open under
  its new name.

  **Re-keying `expanded` without re-fetching those levels was the first thing
  this shipped wrong**, and it is why the rename also calls `loadDir` for every
  level it just re-keyed: a row that is expanded with *no* `childrenCache` entry
  is neither `'loading'` nor a level with entries, so the renamed folder sat open
  and blank — silently, and repaired by collapsing and re-opening it, the
  flaky-not-broken signature this tab has produced before. The cache is keyed by
  path and the paths all moved at once, so the fetch has to move with them; only
  a delete can drop a level and ask for nothing back.

### The tab consequences

`fileTabs.ts` gains two pure transitions, both taking a *subtree* rather than a
path, because the server moves or destroys a folder in one step and the strip has
to follow in one step:

- **`renameSubtree(state, from, to)`.** A renamed file keeps its place in the
  strip and its pane's activation and focus — losing the open editor because the
  file was renamed would be the bug. A renamed directory is the same operation
  over every path at or under it. `isUnder` requires the `/`, so `src2` is not
  under `src`; a prefix test without it says otherwise. The one collision is a
  rename landing on a path **already open in the same pane** (the server allows
  it whenever the name is free on disk, and a *stale* tab for the destination is
  entirely possible): only one survives, the leftmost, because `TabsState`
  forbids a pane listing a path twice, and `active` lands on it either way since
  both copies now name the same file. Dedupe is per pane, so the other pane keeps
  its own copy.
- **`closeSubtree(state, target)`** closes the target and everything under it —
  the bytes those tabs were showing are gone. Expressed as repeated `closeTab`
  rather than its own filter, so activation, focus and the empty-pane
  split-collapse resolve by exactly the rules a manual close already follows;
  each pass closes one tab (so it terminates) and re-asks which pane holds an
  affected path, which is what keeps it correct across a collapse that renames
  the surviving pane to `'left'` mid-loop.

Both go through `FilesView`'s existing `commit()`, never a hand-rolled
`TabsState` write. `commit()` drops the `FileUiState` of every path no longer
open, and it is keyed **by path**, so `submitRename` re-keys the state of the
renamed path (and, for a directory, of everything under it) onto the new path
in the update just before the tabs move (naru task 2743). A renamed file's
draft, Preview/Source choice and open History therefore follow it:
`ContentPane`'s `key={path}` remounts and re-fetches under the new name, and the
unsaved text is still there. (Until that task the state was dropped, which
discarded an unsaved draft unprompted — tolerable when a draft was a mode
someone had entered, not when every open file can hold one.) A destination that
already has state of its own keeps it.

### The gate

`scripts/files-check.sh` grew section 6 for the routes and extended section 7's
per-mode block:

- Rename: the echoed entry for a file (and its content readable under the new
  name, 404 under the old one) and for a folder (whose nested level re-anchors in
  the tree listing and whose content still reads through it); 409 on a taken
  name with the existing file asserted untouched; 422 for a path-shaped, dotted
  or empty `name` and for a `path` naming the project root, with the folder
  asserted to survive; 404 for a traversal (the file above the root asserted
  untouched) and for a missing source.
- Delete: the echoed entry and the file gone from disk and from the content
  route; a non-empty folder removed recursively; the **cache eviction** proven
  the only way it can be — warm the root level first, delete, then assert the
  very next read no longer lists it; 422 for a missing, empty or root `?path=`;
  404 for a traversal and a missing entry.
- Per mode (default **and** `--lan`): both verbs refused with 415 without a JSON
  Content-Type *and* succeeding from a local page, so the 415s are the
  Content-Type half firing rather than the routes being unreachable. The
  successes are a round-trip rename and a create-then-delete, leaving the
  fixtures exactly as they were so the block runs identically in either mode.

`core::files` carries unit tests for both functions (the file/root-level/directory
renames, the three conflict shapes, every non-single-component name, traversal and
absolute-path sources, the root refusal, the recursive folder delete, and the two
`#[cfg(unix)]` symlink cases that pin the parent-not-target rule);
`src/api.rs` covers the handlers (both echoes, the whole error table, a
non-loopback peer refused in default mode with disk asserted untouched, the
no-`local_path` rung, and the tree-cache eviction from both writes);
`fileTabs.test.ts` covers `renameSubtree` (file in place and active, a directory
rewriting both panes with `src2` untouched, the already-open collision, per-pane
dedupe, and the two no-ops) and `closeSubtree` (one file exactly as `closeTab`,
a whole directory, the split collapse, emptying both panes of a split without
stranding one, and the no-op). Everything left — the reveal-on-hover, the
preselected basename, the prompt's focus routing — is khora's, per CLAUDE.md's
standing split.

## Moving an entry and creating a folder (naru task 2745)

The tree's last two IDE gaps: an entry can be moved to another folder of the
same project (by drag, or by a typed "Move to..." for the keyboard and the
phone), and a folder can be created where a file already could. `core::files`
gains `move_path` and `create_tree_dir`, the API two POST routes. Both echo the
existing `FileTreeEntry`, so there is no new ts-rs type, no migration, no
`Store` method and no CLI surface (an agent in a terminal has `mv` and `mkdir`).

This is the write the rename section above left out on purpose, so the
containment argument is restated here for two paths instead of one.

### The containment story, with two paths

- `pub fn move_path(root, rel, dest_dir) -> Result<FileTreeEntry, MovePathError>`
  moves the entry at `rel` into the directory `dest_dir` (`""` or `.` for the
  root) and answers the entry it became.
- **The caller names a destination DIRECTORY, never a destination path.** The
  entry keeps its name. So the new location is `dest.join(name)`, where `dest`
  came out of `safe_path` and `name` is the single component `resolve_entry`
  already held to `single_component` — `create_file`'s rule exactly. No string
  the caller wrote is ever joined to a path unchecked, and there is no second
  name to validate.
- **Both ends go through `safe_path`.** The source is resolved by
  `resolve_entry`, unchanged: the PARENT through `safe_path`, the entry itself
  by name, so a symlink is moved as the link it is and never as its target. The
  destination is resolved by `listed_dir`, which calls `safe_path` and then
  holds the answer to one more rule.
- **Both directories must be ones the tree lists** — `listed_dir`, applied to
  the source's parent and to the destination. The path `safe_path` returns
  must equal `root` plus `rel`'s own components, each a plain name that is not
  in `EXCLUDED_DIRS`. Canonicalizing changes a path only by resolving `.`/`..`
  or by following a symlink, so that one equality refuses a symlinked directory
  (which `tree_level` lists as a file leaf, never as a place to put things —
  whether it points outside the root or inside it), an excluded directory
  anywhere along the path, and every spelling of a real directory other than
  the one its rows carry (`src/../docs`, `./docs`, `docs/`, `/docs`). The entry
  itself may not be an excluded name either. A move never reaches into, or
  drops something into, a place the tree does not show. All of these are
  `NotFound`: as far as the tree is concerned there is no such folder.
- **`rename_path` is untouched.** Its `name` is still one component, its route
  still cannot express a move, and its tests did not change. That is why the
  move is a sibling route rather than an optional `dir` on the rename PATCH: a
  body that *may* carry a destination would turn "this route cannot move
  anything" from something `single_component` enforces into something that
  depends on which fields were sent.

The refusals:

- **The root as source** is `Validation` — `resolve_entry`'s rule, as for a
  rename or a delete.
- **A folder into itself or anything under it** is `Validation`. It is tested
  on canonical paths: the destination already is one, and a real directory can
  be canonicalized without changing what it names, so a different spelling of
  the same folder on a case-insensitive filesystem is still caught.
  `Path::starts_with` compares whole components, so `src2` is not inside `src`.
- **Already in that folder** is `Validation`. The UI never sends it (a drop on
  the current parent is a no-op with no request); the server says so rather
  than reporting the entry as a conflict with itself.
- **A taken name is `Conflict`** and nothing is overwritten or merged — a
  folder landing on a folder of the same name is a conflict too. The test is
  `symlink_metadata()`, as for every destination here, so a dangling symlink is
  a name taken. On a filesystem that folds case or unicode normalisation
  (macOS), that lookup finds the differently spelled entry, so `Readme.md` onto
  `README.md` and `café` in its two normal forms conflict instead of clobbering.
  Like the rename, the checks and the `fs::rename` are separate steps. Something
  else writing in the folder at the same moment can get between them: a name
  that appears in the destination is not caught, and neither is a directory
  swapped for a symlink after it was resolved. Every write on this tab has that
  window; closing it needs directory-handle syscalls this module does not use.
- **Another filesystem is `CrossDevice`.** The move is one `fs::rename`, which
  is atomic and cannot cross a mount. That error is reported (422) and never
  papered over with a copy and a delete, which would not be atomic and could
  leave half a folder in each place.

`pub fn create_tree_dir(root, rel) -> Result<FileTreeEntry, CreateFileError>`
is `create_file` for a folder: the parent through `safe_path`, the final
component through `single_component`, `fs::create_dir` (one level, never
`create_dir_all`), a taken name `Conflict`. It is not `create_dir`, which
serves the unscoped new-project folder picker and has no root to be contained
within. One rule of its own: an `EXCLUDED_DIRS` name is `Validation`, because
the folder would be created and then never listed.

### The routes

`POST /api/projects/{id}/files/entry/move` (body `{path, dir}`) and
`POST /api/projects/{id}/files/dir` (body `{path}`), both echoing the
`FileTreeEntry`.

- Both carry `require_agent_access` and sit inside the Content-Type gate, like
  every other write under `local_path`.
- Error mapping is the rename's: `NotFound` → 404, `Validation(reason)` → 422
  with the reason verbatim, `Conflict` → 409 `already exists: <name>`.
  `CrossDevice` is a 422 `validation`.
- **A move evicts two `files_tree_cache` levels**, the one the entry left and
  the one it joined; a new folder evicts the one it landed in.

### The tree's controls

- **New folder is the new-file row with a flag.** A `⊞` sits after every `+`
  (each folder row, and the tree header for the root) and wears
  `.files-tree-add`. `TreeAction`'s `create` kind gained `folder: boolean`, so
  it is the same inline naming row and "at most one inline row" stays true by
  construction. `newFile.ts` validates the name for both (its optional `noun`
  only words the message), and the server's 404/422/409 land in the same slot.
  On success the level is re-read; no tab opens.
- **"Move to..." is a fourth `TreeAction` kind**, `move`, behind a `↪` after
  the rename `✎` on every row. It opens an input on a row of its own under the
  entry (the name stays on screen; this edits where it lives, not what it is
  called), prefilled with the current parent folder and fully selected. Blank
  or `/` is the project root. Enter submits, Escape and blur cancel.
  `treeMove.ts`'s `normalizeDestDir` refuses `.`/`..` components and
  backslashes before any request; a destination equal to the current folder is
  a plain cancel. This is the route for the keyboard and for the phone tier,
  where there is no drag.
- **Every row is draggable, with one `dragstart`.** `onRowDragStart` fills the
  module slot `treeDragging` (`dataTransfer` data cannot be read during
  `dragover`, the tab strip's reason for its own `dragging` slot), sets the
  `application/x-naru-tree-path` type, and for a file row also calls
  `setDragOutData`, so the same drag still copies to the desktop
  (`effectAllowed` stays `copyMove`). A folder row is move-only. `dragend` and
  `drop` both clear the slot, the highlight and the hover timer.
- **Three drags, told apart by which slot is set.** The tab strips and the
  split zones read only `dragging`; the move handlers read only
  `treeDragging`; the upload handlers call `isOsFileDrag(types, dragging !==
  null || treeDragging !== null)`, so a tree-row drag never raises the upload
  overlay and an OS file drag never moves anything.
- **Drop targets are the upload's** (`dropTarget()`): a folder row is that
  folder, a file row its parent, anywhere else in the tree pane the project
  root. A legal target gets `.move-target`; a collapsed folder rested on for
  600 ms opens. `treeMove.ts`'s `moveTarget` decides before any request: the
  entry's current folder (or a folder onto itself) is a no-op, with
  `dropEffect` `none` and no request; a folder into its own subtree is not
  highlighted, and dropping there shows the refusal in the tree's note without
  asking the server.
- **After a move, path-keyed state moves as for a rename.** `submitRename`'s
  re-keying became `applyPathMove(from, to, isDir)`, shared by both:
  `FileUiState` (so an unsaved draft follows), the tabs through
  `renameSubtree` and `commit()` (both panes of a split), `childrenCache` and
  `expanded` with a `loadDir` for each re-keyed level, and the Go to file
  recents (`quickOpen.ts`'s `remapRecent`). Then the level the entry left and
  the one it joined are both re-read and the destination is expanded. A drop
  closes any open inline row first, so a pending rename or delete cannot be
  left pointing at a path that moved.

### Gates

`core::files` unit tests cover a file and a folder moved (into a folder, and
back to the root spelled `""` and `.`), every refusal above, traversal and
absolute paths on either end with the directory beside the root asserted
untouched, excluded directories as either end, the case/normalisation conflict
(asserted whichever way the filesystem under test behaves), and the
`#[cfg(unix)]` symlink cases: a link moved as a name, and a symlinked directory
refused as a destination and as a source's parent. `src/api.rs` covers the
handlers (echoes, the error table, a non-loopback peer refused with disk
untouched, the no-`local_path` rung, both evictions). `scripts/files-check.sh`
section 6c drives both routes over HTTP and section 7 asserts the 415 and the
success per serve mode. `treeMove.test.ts` covers the legality check and
the typed-destination normaliser, `quickOpen.test.ts` the recents mapping and
`fileTabs.test.ts` a move across directories with both split panes.

## Delimited files as tables (mesa task 1110)

A `.csv` or `.tsv` opens as a **table** rather than as raw text — the third file
kind whose content view is not the bytes, after rendered markdown and an inline
image, and like both of those it is a *rendering* decision only: no route, no
`src/core/files.rs` read path and no store change.

**The delimiter is server-derived, never sniffed.** `language_of` gained two
tags, `csv` and `tsv` — two rather than one precisely so the character that
separates the fields comes from the same extension table that already decides
every other thing about how a file is displayed, and `frontend/src/fileCsv.ts`'s
`delimiterFor` maps the tag onto `,` or a tab. A file Naru tags neither way is
never tabulated, whatever its content looks like.

The parsing lives in that module, with `fileCsv.test.ts` beside it (CLAUDE.md's
frontend-test invariant — the same rule that produced `newFile.ts` and
`fileTabs.ts`): `parseDelimited` is one pass over the text, RFC4180-ish, so a
quoted field may hold the delimiter, a doubled `""` or a newline, CRLF and LF
both end a record, and a trailing newline produces no phantom final row. Two of
its rules are there because the obvious version of each is a silent
data-corrupter:

- **Only a `"` at the start of a field opens quoting.** "Any quote opens
  quoting" turns one inch mark or one unescaped apostrophe-style quote into a
  quoted field that runs to the end of the file — every remaining row collapsed
  into a single cell, with nothing on screen to say so. Elsewhere a `"` is an
  ordinary character, so `He said "hi" today` keeps its quotes. A quoted field
  still open at EOF ends there with what it had.
- **A first record that is a single empty field answers `null`.** That is what a
  file with a leading blank line looks like, and taking it as the header would
  demote the real header to a data row and clip every row to one column.

`null` — with no records at all, the other degenerate case — is what makes the
pane fall through to the ordinary highlighted-text render it always had, so a
file that is not really delimited never renders as a one-column table. Ragged
rows are kept exactly as parsed and padded/clipped to the header's width by the
component, since a short `<tr>` slides every cell after it under the wrong
column.

Two limits are deliberate:

- **The table is the preview; Source still shows raw text.** A delimited file
  is one of the rendered types (naru task 2743): it opens as the table, and the
  header's Source toggle gives the same code editor and Save as any other text
  file (the `showEditor` branch wins first in the content pane's ternary);
  Preview comes back to the table, parsed from the draft once there is one.
  There is no cell editing, and `editable` is `!is_binary && !truncated` as it
  was (held true, too, while a draft is unsaved). A table
  that could be typed into is a different feature with its own questions —
  quoting on write, what a ragged row means, what happens to a file the parse
  disagreed with.
- **1000 data rows are rendered.** Every row is live DOM, and a file within
  the edit cap can still hold tens of thousands; past the cap the view
  renders the first 1000 and a muted note, so a capped view says what it is
  short of instead of quietly ending. Download is how the whole file is read.

  The note **claims only what is true**, which is why `CsvBody` takes
  `FileContentView.truncated` as well as the table. The parser's `total` counts
  the rows in the text this pane was handed, and on a file over
  `FILE_EDIT_CAP` that text is the first 256 KiB — so `Showing first 1,000 of
  13,717 rows.` on a 20,000-row file is not a rounding error but a wrong number.
  A `truncated` file therefore gets `Showing the first 1,000 rows; the file was
  truncated before it was read.` and no total at all; an untruncated one keeps
  `Showing first 1,000 of 24,318 rows.`, where the count is the whole file's.

One layout rule is load-bearing, and it is the reason the content element
carries an **`is-table` modifier class** on this branch alone. A sticky
`<thead>` is clamped to *its own* scroller, so `.files-content-csv-wrap` has to
be it (`flex: 1; min-height: 0`) rather than `.files-pane-body`. But `flex: 1`
fills a *bounded* container, and `.files-content` is deliberately unbounded —
`min-height: 100%` with no maximum, which is what the status bar's pinning needs
— so the wrap simply grew to the table's full 23,754px, never scrolled, and the
header rode off the top of a long file. `.files-content.is-table` gives that one
branch a definite `height: 100%` (of the pane body's own flex-resolved height)
and drops the `min-height` back to 0. Scoped to the class rather than changed on
`.files-content`, which the editor, markdown, code, image and binary branches
all share and none of which wants a bound.

The wrap also carries **no top padding**: a scroll container's top padding is
scrollable content and the sticky header pins below it, which left a 0.5rem band
of the *scrolled* row visible above the pinned header, moving as you scroll. The
column's own `gap` is what separates the table from the header block above it.

The find bar is **not** offered over the table, the same exclusion markdown
already carries and for the same reason: it matches offsets into `data.content`
and reveals them by line, and a table shows no lines. In Source the file is
text again and is findable like anything else.

## Rendered HTML (mesa task 1249)

A `.html`/`.htm` file gets the treatment `.md` already had: it opens as the
rendered page (its **Preview**), the header's **Source** toggle shows the raw
source in the `CodeEditor` (the `showEditor` branch runs before every content
branch), and Preview comes back to the rendered page — rendering the draft once
there is one, saved or not.

The branch is keyed on the **path's final extension**
(`frontend/src/fileHtml.ts`'s `isHtmlDocumentPath`), never on
`data.language === 'html'`: `language_of` sends `.vue`, `.svelte` and `.astro`
to `html` too, and those are component sources whose read view must stay
highlighted code. `.htm` has no server language at all and still renders here —
the predicate answers "is this a web page", not "which grammar colours it".

The document is handed to an `<iframe srcDoc>` under an **empty `sandbox`** —
no `allow-scripts`, no `allow-same-origin`, no `allow-top-navigation`. That is
deliberately stricter than the artifact render route (`docs/artifacts.md`),
which grants `allow-scripts` because an artifact is a mockup an agent wrote in
order to be run; a repo file is opened to be read, and an empty sandbox also
leaves the frame's origin opaque, so the page cannot reach Naru's DOM, storage
or cookies. Relative asset paths (`img`, `link`) therefore do not resolve —
the frame has no base URL and nothing rewrites them the way `markdownAssets.ts`
rewrites a markdown image src.

Truncation is markdown's handling exactly: the header's `truncated` badge is
the whole statement and `editable` is already false there, so a capped document
renders as far as its bytes got. The find bar is **not** offered over the
preview — the same exclusion markdown and the CSV table carry, for the same reason
(a rendered page has no offsets into `data.content`, and here it is inside a
frame this page cannot even read); in Source it is text again and findable
like anything else.

## Uploading files into the tree (naru task 2732)

The tab's first way to bring an *existing* file in: drop it on the tree, or pick
it with the Upload control. `core::files` gains `upload_file`, the API one route,
and the frontend a pure module (`fileUpload.ts`). No new ts-rs type (the echo is
the existing `FileTreeEntry`), no migration, no CLI twin (`cp` exists). Folder
upload, multipart/chunked upload and paste-to-upload are non-goals.

### The route

`POST /api/projects/{id}/files/upload`, body
`{dir, name, content_base64, overwrite}`, echoing the `FileTreeEntry` written.
`dir` is a directory of the tree (`""` or `.` for the root); `name` is one name
inside it, never a path; `overwrite` defaults to `false`.

- **JSON with base64 content, not multipart** — the attachments route's choice,
  for its reason: a multipart or raw body would need a carve-out from the
  `Content-Type: application/json` gate that is this API's CSRF guard.
- **The cap is 25 MiB of decoded bytes** (`files::MAX_UPLOAD_BYTES`, defined as
  the attachments figure), enforced in `core`. The route carries its own
  `DefaultBodyLimit` (`FILES_UPLOAD_BODY_LIMIT`, the cap × 4/3 + 1 MiB), so an
  over-cap file reaches `core` and is refused as a JSON 422; a body past even
  that limit is a JSON 422 too, because the handler takes its body as a
  `Result<Json<_>, JsonRejection>`. Neither is ever a bare 413.
- **Errors**: 404 `not_found` (`dir` doesn't resolve, isn't a directory, the
  write failed, or the project has no live `local_path`); 422 `validation` (a
  name that is not one usable component, invalid base64, over the cap, or a
  *folder* already holding the name — which no flag replaces); 409 `conflict`
  (a file or symlink holds the name and `overwrite` is not set).
- **Gate**: `require_agent_access` plus the Content-Type gate, the pairing every
  write under `local_path` has. The `files_tree_cache` entry for `dir` is
  evicted before the response, as after every write here.

### Containment and the overwrite

Containment is `create_file`'s rule with nothing added: `dir` goes through
`safe_path` (so a traversal, an absolute path, a symlinked directory leading
outside the root and a missing directory are all `NotFound`) and `name` through
`single_component`, which is what keeps `parent.join(name)` inside `parent`.
Like every other Files route, this checks containment in the project folder and
nothing narrower: a directory the tree hides (`EXCLUDED_DIRS`) is not *listed*,
but a caller naming it by path reaches it here exactly as it does through the
content routes.

A taken name is never replaced silently, and the write never follows a symlink:

- **Without `overwrite`** an existing entry is `Conflict`, and the file is
  opened with `create_new`, so a name that appears between the check and the
  write still conflicts rather than being clobbered (and `O_EXCL` refuses a
  symlink outright).
- **With `overwrite`** the bytes go to a temporary `.naru-upload-<pid>-<nanos>`
  file in the same directory, which is renamed over the name. A rename replaces
  the *name*: a symlink sitting there is replaced as a link and whatever it
  points at — possibly outside the root — is never written through, which an
  in-place `fs::write` would have done. It also means a reader never sees a
  half-written file. A regular file being replaced keeps its permission bits
  (an executable script stays executable); the temporary is removed on any
  failure.
- **A directory** holding the name is `Validation` with or without the flag.

### Gates

`core::files` unit tests cover binary bytes round-tripping, the root spellings
and a zero-byte file, every `NotFound` directory shape (including a directory
symlink that escapes), every non-single-component name, the cap at exactly the
limit and one byte over, the conflict/overwrite pair with no temporary left
behind, the directory refusal, the kept mode, and the symlink case (conflict
without the flag; replaced as a name with it, target untouched). `src/api.rs`
covers the echo, the whole error table, a non-loopback peer refused in default
mode with disk untouched, the no-`local_path` rung and the cache eviction.
`scripts/files-check.sh` section 6b drives the route over HTTP (a PNG compared
byte for byte, both over-size refusals asserted to be JSON) and section 7
asserts the 415-without-JSON / success-with pairing in default mode and `--lan`.

### The drop targets and the Upload control

The browser half of the route above. Every decision is a pure function in
`frontend/src/fileUpload.ts` (tested in `fileUpload.test.ts`); `FilesView.tsx`
only wires them. The name rules are `newFile.ts`'s `newFilePath`, reused.

- **What is an upload.** A drag whose `dataTransfer.types` includes `"Files"`
  *and* while the module `dragging` slot is `null`. A tab drag sets only
  `text/plain` and fills the slot, so it can never be mistaken for one, and the
  tab strips' and split edge's handlers already return on `dragging === null`,
  so they ignore an OS drag.
- **Where a drop lands.** The handlers sit on the `.files-view` root, so every
  part of the tab accepts. A folder row means that folder, a file row its
  folder, and anything else — the empty tree area, either content pane, the
  search panel, the tree pane when collapsed — the project root. Rows carry
  `data-upload-path` / `data-upload-row`; `uploadTargetDir` decides. Every OS
  file drag over the tab is `preventDefault()`ed, target or not, so a miss
  never navigates the browser to the file. The destination is painted
  (`.upload-target` on the folder row, `.upload-root` on the layout for the
  root) and named in a click-through `.files-upload-hint`; `dragleave` clears it
  only when the pointer leaves the view, so entering a child does not flicker.
- **The Upload control.** A `↑` beside the root's `+` in the tree head
  (`.files-tree-upload`, always visible, including the phone tier) clicks a
  hidden `<input type="file" multiple class="files-upload-input">` and runs the
  same flow as a drop into the root. The input is emptied after every pick so
  the same file twice still fires `change`. Neither exists on the placeholders
  (no linked folder, dead folder), which render instead of the layout.
- **The flow.** Files go one at a time. Each is checked first — a name
  `newFilePath` refuses, or over `MAX_UPLOAD_BYTES` (25 MiB; zero bytes is
  fine) — and then read with `FileReader.readAsDataURL`, cutting the prefix
  (no `btoa`). A **409** raises an inline Replace question
  (`.files-upload-replace`, the `.confirm-delete` pair, *cancel* autofocused,
  Escape cancels); *replace* resends with `overwrite: true`, *cancel* records
  the file as skipped, and the remaining files carry on. Any other failure is
  recorded with the server's message and the rest still upload. Progress
  (`.files-upload-progress`) names the file and its place in the batch.
- **After.** The affected level is reloaded through `reloadLevel` and its folder
  expanded; exactly one uploaded file opens in the focused pane, as a created
  file does. What happened stays in `.files-upload-summary` — an "Uploaded N
  files." line and one error line per file that did not go — until dismissed or
  the next upload. A second drop mid-batch is refused with a message.
- **Folders** are out of scope: `webkitGetAsEntry()?.isDirectory` finds them
  (where the API is missing every entry is treated as a file, and a folder then
  fails at read time with its own message) and the summary says "Folders cannot
  be dropped yet." Files dropped alongside still upload.
- **Replacing an open file.** A confirmed replace does not wait for the watch
  stream: it bumps a per-path counter that is part of
  that tab's content fetch key (`ContentPane`'s `reload`) and the bytes are
  re-read. An unsaved draft in that file is **discarded** (`NO_DRAFT`), not
  offered as a conflict: the person answered "Replace", and a draft kept would write over
  the upload on the next save.
- **A batch belongs to one project.** `FilesView` stays mounted across a project
  switch, so a run counter (`uploadRun`) is bumped when `projectId` changes or
  the tab unmounts; a batch from before the bump stops after its current
  request, an open Replace question is answered "no", and nothing of it reaches
  the next project's tree, tabs or status area. A drop that arrives while a
  batch is running is refused with a note beside the progress line.
- **Frames and players** (`iframe`, `video`, `audio`) get `pointer-events: none`
  while a file drag is over the tab, since they would otherwise swallow the
  drop. `endDrag()` clears the tab-drag slot too: a tab that changed panes is
  unmounted mid-drag and may never fire `dragend`, and a stale slot would make
  every later file drag look like a tab drag.

## Dragging files out to the desktop (naru task 2733)

A file row of the tree and a file tab set, on `dragstart`, `text/plain` (the
project-relative path — a terminal or chat box takes it), `text/uri-list` (the
absolute download URL) and the Chromium `DownloadURL` triple
`<mime>:<name>:<absolute url>`, with `effectAllowed = 'copyMove'` so tab
reorder/split (a move) and the external save (a copy) coexist. The builder is
`frontend/src/fileDragOut.ts` (pure, tested): the name field has `:`, `/` and
control characters replaced by `_` (a colon would end the field), the mime comes
from `imageMimeForPath` / `mediaMimeForPath`, else `application/octet-stream`,
and the URL is `location.origin` + the download route, so it works on the LAN
origin too. No server change: the route keeps its attachment/octet-stream
boundary.

**Browser support.** Only Chromium (Chrome, Edge, Arc, Brave) acts on
`DownloadURL`. Safari, Firefox and the native Mac app's WKWebView ignore it; the
drag there still carries the path text. The fallback that works everywhere is
the `↓` Download button on every file row (always visible under `hover: none`,
so reachable by touch), which reuses the content pane's fetch
(`downloadProjectFile`); a 404 or a file over `FILE_DOWNLOAD_CAP` (100 MiB)
renders as an inline note under the row. A drag of an over-cap file produces a
failed browser download — accepted. Folders are not draggable out and have no
Download (no archive route). The UI shows no hint promising drag-out.
