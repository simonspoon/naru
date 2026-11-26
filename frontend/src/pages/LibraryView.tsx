import { useRef, useState, type MouseEvent } from 'react'
import {
  adoptLibraryHook,
  applyLibrarySync,
  createLibraryItem,
  deleteLibraryItem,
  exportLibrary,
  forkLibraryItem,
  setLibraryModel,
  getLibraryHook,
  getLibrarySync,
  importLibrary,
  listLibrary,
  listLibraryVersions,
  listOrphanHooks,
  listProjects,
  previewLibraryImport,
  registerLibraryHook,
  resolveLibraryBuiltin,
  unregisterLibraryHook,
  updateLibraryItem,
} from '../api'
import { CodeEditor } from '../components/CodeEditor'
import { ConfirmDelete } from '../components/ConfirmDelete'
import { bundleFilename, parseBundle, summarizeImport } from '../libraryBundle'
import { builtinReview } from '../libraryBuiltinUpdate'
import { historyEntries } from '../libraryHistory'
import {
  IMPORT_CHOICES,
  defaultImportChoice,
  importDatesLabel,
  importOrientation,
  importResolutionsFor,
  importRowKey,
  importStatusExplains,
  importStatusLabel,
  isPickable,
  summarizePreview,
  type ImportChoice,
} from '../libraryImport'
import {
  displayRegistrations,
  enableError,
  hookBadgeLabel,
  defaultsLabel,
  hookRefFor,
  hookRefsFor,
  type HookRef,
  matcherPayload,
  matcherText,
  offersHooks,
  orphanAdoptDisabledReason,
  orphanAdoptLabel,
  orphanKey,
  orphanScopeLabel,
  orphanScopesFor,
  registrationLabel,
} from '../libraryHooks'
import { modelChoices, modelFromSelect, modelPill, modelSelectValue } from '../libraryModel'
import { diffLines, foldOverrides, hunksOnly, itemKey } from '../libraryOverride'
import { loadGrants, parseManifest, revoke } from '../panelSdk'
import {
  LIBRARY_KINDS,
  LIBRARY_SCOPES,
  commandPath,
  draftError,
  draftFrom,
  emptyDraft,
  isDirty,
  isSavable,
  kindLabel,
  offersExport,
  payloadFor,
  scopeLabel,
  type LibraryDraft,
} from '../libraryDraft'
import {
  SKILL_FILE,
  addFile,
  changedFiles,
  fileList,
  filesPayload,
  pathError,
  removeFile,
  selectionAfter,
  setFileText,
  textOf,
} from '../librarySkillFiles'
import { promptPlaceholder } from '../promptPlaceholders'
import {
  changeDatesLabel,
  defaultChoice,
  diffLineClass,
  diffMark,
  diffOrientation,
  hasDiff,
  needsAttention,
  resolutionsFor,
  resultLabel,
  rowKey,
  statusExplains,
  statusLabel,
  summarize,
  type DiffOrientation,
} from '../librarySync'
import type { LibraryBundle } from '../types/LibraryBundle'
import type { LibraryDiffLine } from '../types/LibraryDiffLine'
import type { LibraryHookStatus } from '../types/LibraryHookStatus'
import type { LibraryImportResult } from '../types/LibraryImportResult'
import type { LibraryImportRow } from '../types/LibraryImportRow'
import type { LibraryItem } from '../types/LibraryItem'
import type { LibraryOrphanHook } from '../types/LibraryOrphanHook'
import type { LibrarySyncResult } from '../types/LibrarySyncResult'
import type { LibrarySyncRow } from '../types/LibrarySyncRow'
import type { Project } from '../types/Project'
import { useFetch } from '../useFetch'
import {
  LIBRARY_TABS,
  libraryLinkTarget,
  libraryTabHref,
  libraryTabLabel,
  type LibraryRoute,
  type LibraryTab,
} from '../libraryTab'
import { ScriptsView } from './ScriptsView'
import { WorkflowsOverview } from './WorkflowsOverview'

/** Prism grammar for the body editor: a hook or a tool is shell, a panel is
 * HTML, everything else on this surface — agent/skill/prompt bodies and a
 * CLAUDE.md — is markdown. */
function bodyLanguage(kind: LibraryItem['kind']): string {
  if (kind === 'panel') return 'html'
  return kind === 'hook' || kind === 'tool' ? 'sh' : 'md'
}

/** The tab label for a panel opened from its row: the manifest's title, else
 * the item's name, cut to 24 characters. */
function panelTabLabel(item: LibraryItem): string {
  const m = parseManifest(item.body)
  const title = 'error' in m ? undefined : m.title
  return (title ?? item.name).slice(0, 24)
}

/** The create/edit form. Mounted fresh per item (a `key` on the caller), so
 * the draft state is seeded once and never has to re-sync mid-edit. */
function LibraryForm({
  item,
  projects,
  onClose,
  onSaved,
}: {
  item: LibraryItem | null
  projects: Project[]
  onClose: () => void
  onSaved: () => void
}) {
  const [draft, setDraft] = useState<LibraryDraft>(() => (item === null ? emptyDraft() : draftFrom(item)))
  const [saving, setSaving] = useState(false)
  const [error, setError] = useState<string | null>(null)
  // A skill is a folder (mesa task 1605): which of its files the editor shows,
  // and the path being typed into "add file". Only an existing, stored skill
  // edits its siblings — a create or a built-in fork has none to show.
  const [selected, setSelected] = useState(SKILL_FILE)
  const [newPath, setNewPath] = useState('')
  const editsFiles = item !== null && !item.builtin && draft.kind === 'skill'
  const shown = editsFiles ? selectionAfter(selected, draft.files) : SKILL_FILE
  const newPathError = newPath === '' ? null : pathError(newPath.trim(), draft.files)

  // Kind/scope/project are fixed at creation (the PATCH contract carries
  // name/body/export_command) — editing an *existing* row, stored or
  // built-in, never offers to change them.
  const locked = item !== null

  function submit(e: React.FormEvent) {
    e.preventDefault()
    setSaving(true)
    setError(null)
    const payload = payloadFor(draft)
    const write =
      item === null
        ? createLibraryItem(payload)
        : item.builtin
          ? forkLibraryItem(item.builtin_id!, payload.body, payload.export_command)
          : updateLibraryItem(item.id!, {
              name: payload.name,
              body: payload.body,
              export_command: payload.export_command,
              files: filesPayload(draft.kind, draft.files),
            })
    write.then(
      () => {
        setSaving(false)
        onSaved()
      },
      (err: unknown) => {
        setSaving(false)
        setError(err instanceof Error ? err.message : String(err))
      },
    )
  }

  function addNew() {
    const path = newPath.trim()
    if (path === '' || pathError(path, draft.files) !== null) return
    setDraft({ ...draft, files: addFile(draft.files, path) })
    setSelected(path)
    setNewPath('')
  }

  const invalid = draftError(draft)

  return (
    <form className="panel-form library-form" onSubmit={submit}>
      <h2>
        {item === null ? 'New library item' : `Edit ${item.name}`}
        {item?.builtin && <span className="library-badge">built-in</span>}
      </h2>
      {item?.builtin && (
        <p className="muted">
          Editing a built-in forks it into your own copy — Naru never changes
          it for you. If a later Naru ships a different built-in body, the
          fork is flagged for review, and you choose what to do.
        </p>
      )}

      <div className="library-form-row">
        <label>
          Kind{' '}
          <select
            value={draft.kind}
            disabled={locked}
            onChange={(e) =>
              setDraft({ ...draft, kind: e.target.value as LibraryDraft['kind'] })
            }
          >
            {LIBRARY_KINDS.map((k) => (
              <option key={k} value={k}>
                {kindLabel(k)}
              </option>
            ))}
          </select>
        </label>
        <label>
          Scope{' '}
          <select
            value={draft.scope}
            disabled={locked}
            onChange={(e) =>
              setDraft({
                ...draft,
                scope: e.target.value as LibraryDraft['scope'],
                projectId: e.target.value === 'user' ? '' : draft.projectId,
              })
            }
          >
            {LIBRARY_SCOPES.map((s) => (
              <option key={s} value={s}>
                {scopeLabel(s)}
              </option>
            ))}
          </select>
        </label>
        {draft.scope === 'project' && (
          <label>
            Project{' '}
            <select
              value={draft.projectId}
              disabled={locked}
              onChange={(e) => setDraft({ ...draft, projectId: e.target.value })}
            >
              <option value="">choose a project…</option>
              {projects.map((p) => (
                <option key={p.id} value={p.id}>
                  {p.name}
                </option>
              ))}
            </select>
          </label>
        )}
      </div>

      <input
        type="text"
        value={draft.name}
        placeholder="name — half the file's path"
        required
        disabled={item?.builtin}
        onChange={(e) => setDraft({ ...draft, name: e.target.value })}
      />

      {offersExport(draft.kind) && (
        // A prompt's one extra switch (mesa task 1139): the same text is
        // reachable from a hook template as `{prompt:<name>}` either way; on,
        // it is also written to Claude's commands folder — byte for byte, no
        // frontmatter added — so `/<name>` works as a slash command too.
        // Turning it off removes that file (unless it was hand-edited).
        <label className="library-export-switch">
          <input
            type="checkbox"
            checked={draft.exportCommand}
            onChange={(e) => setDraft({ ...draft, exportCommand: e.target.checked })}
          />{' '}
          also a slash command
          <span className="muted library-meta">
            {' '}
            — synced to <code>{commandPath(draft.name === '' ? '<name>' : draft.name)}</code>
          </span>
        </label>
      )}

      {editsFiles && (
        <div className="library-skill-files">
          <div className="library-skill-file-tabs" role="tablist">
            {fileList(draft.files).map((path) => {
              const changed = changedFiles(
                item.body,
                item.files ?? {},
                draft.body,
                draft.files,
              ).includes(path)
              return (
                <span
                  key={path}
                  className={`library-skill-file${path === shown ? ' active' : ''}`}
                >
                  <button
                    type="button"
                    role="tab"
                    aria-selected={path === shown}
                    onClick={() => setSelected(path)}
                  >
                    {path}
                    {changed ? ' •' : ''}
                  </button>
                  {path !== SKILL_FILE && (
                    <button
                      type="button"
                      className="library-skill-file-remove"
                      title={`remove ${path}`}
                      aria-label={`remove ${path}`}
                      onClick={() => setDraft({ ...draft, files: removeFile(draft.files, path) })}
                    >
                      ×
                    </button>
                  )}
                </span>
              )
            })}
          </div>
          <div className="library-skill-file-add">
            <input
              type="text"
              value={newPath}
              placeholder="add file, e.g. notes.md or deep/more.md"
              aria-label="new file path"
              onChange={(e) => setNewPath(e.target.value)}
              onKeyDown={(e) => {
                if (e.key === 'Enter') {
                  e.preventDefault()
                  addNew()
                }
              }}
            />
            <button
              type="button"
              disabled={newPath.trim() === '' || newPathError !== null}
              onClick={addNew}
            >
              add file
            </button>
            {newPathError !== null && <span className="error">{newPathError}</span>}
          </div>
        </div>
      )}

      <div className="library-body-editor">
        <CodeEditor
          key={shown}
          value={editsFiles ? textOf(shown, draft.body, draft.files) : draft.body}
          language={bodyLanguage(draft.kind)}
          autoFocus={false}
          // Every body on this surface is prose in markdown — an agent
          // definition, a skill, a CLAUDE.md — written in paragraph-long
          // lines, so scrolling sideways to read one is the wrong default
          // here even though it is the right one for a script. Fixed rather
          // than a toggle: the Files tab offers the choice because it browses
          // arbitrary repos, and this box only ever holds the one shape.
          wrap
          onChange={(text) =>
            setDraft(
              editsFiles && shown !== SKILL_FILE
                ? { ...draft, files: setFileText(draft.files, shown, text) }
                : { ...draft, body: text },
            )
          }
        />
      </div>

      <div className="inline-edit-actions">
        <button
          type="submit"
          disabled={saving || !isSavable(draft) || !isDirty(item, draft)}
        >
          {saving ? 'saving…' : item === null ? 'create' : item.builtin ? 'fork' : 'save'}
        </button>
        <button type="button" onClick={onClose}>
          cancel
        </button>
      </div>
      {invalid !== null && <span className="error">{invalid}</span>}
      {error !== null && <span className="error">{error}</span>}
    </form>
  )
}

/**
 * The review under a fork whose built-in changed (mesa task 1349): the fork
 * diffed against the current built-in, and the three answers — keep the fork,
 * take the built-in, or merge by hand. Every answer is one
 * `POST /api/library/{id}/builtin` and clears the flag; the page refetches.
 * Taking the built-in replaces the fork's body, so it asks first (the history
 * still keeps the old body). Merge opens an editor seeded with the fork, the
 * built-in read-only beside it.
 */
function LibraryBuiltinReview({
  itemId,
  kind,
  fork,
  builtin,
  onResolved,
}: {
  itemId: number
  kind: LibraryItem['kind']
  fork: string
  builtin: string
  onResolved: () => void
}) {
  const [confirmingTake, setConfirmingTake] = useState(false)
  const [merging, setMerging] = useState(false)
  const [merged, setMerged] = useState(fork)
  const [saving, setSaving] = useState(false)
  const [error, setError] = useState<string | null>(null)

  function resolve(action: 'keep' | 'take' | 'merge', body?: string) {
    setSaving(true)
    setError(null)
    resolveLibraryBuiltin(itemId, action, body).then(
      () => {
        setSaving(false)
        onResolved()
      },
      (err: unknown) => {
        setSaving(false)
        setError(err instanceof Error ? err.message : String(err))
      },
    )
  }

  return (
    <div className="library-override-diff library-builtin-review">
      <p className="muted">
        A newer Naru ships a different body for this built-in.{' '}
        <span className="library-diff-removed">-</span> your fork{' · '}
        <span className="library-diff-added">+</span> the new built-in
      </p>
      <pre className="library-sync-difflines">
        {diffLines(fork, builtin).map((line, i) => (
          <div key={i} className={diffLineClass(line)}>
            <span className="library-diff-mark">{diffMark(line)}</span>
            {line.text}
          </div>
        ))}
      </pre>
      <div className="inline-edit-actions">
        <button type="button" disabled={saving} onClick={() => resolve('keep')}>
          Keep my fork
        </button>
        {confirmingTake ? (
          <span className="confirm-delete">
            <span className="confirm-message">
              Replace your fork's body with the built-in? History keeps the old one.
            </span>
            <button
              type="button"
              className="danger"
              disabled={saving}
              onClick={() => resolve('take')}
            >
              confirm
            </button>
            <button type="button" disabled={saving} onClick={() => setConfirmingTake(false)}>
              cancel
            </button>
          </span>
        ) : (
          <button type="button" disabled={saving} onClick={() => setConfirmingTake(true)}>
            Take the built-in
          </button>
        )}
        <button type="button" disabled={saving} onClick={() => setMerging(!merging)}>
          {merging ? 'Close merge' : 'Merge…'}
        </button>
      </div>
      {merging && (
        <>
          <div className="library-builtin-merge">
            <div className="library-body-editor">
              <p className="muted">your merge (starts as your fork)</p>
              <CodeEditor
                value={merged}
                language={bodyLanguage(kind)}
                autoFocus={false}
                wrap
                onChange={setMerged}
              />
            </div>
            <div>
              <p className="muted">the new built-in (read-only)</p>
              <pre className="library-sync-difflines library-builtin-readonly">{builtin}</pre>
            </div>
          </div>
          <div className="inline-edit-actions">
            <button type="button" disabled={saving} onClick={() => resolve('merge', merged)}>
              {saving ? 'saving…' : 'Save merge'}
            </button>
          </div>
        </>
      )}
      {error !== null && <p className="error">{error}</p>}
    </div>
  )
}

/**
 * The version-history panel for one stored item (mesa task 1112): the versions
 * down the left, newest first, and beside them the selected one's diff against
 * the version immediately older — or its whole body. Built-ins have no history
 * (there is no row until a fork creates one), so the caller never mounts this
 * for one.
 *
 * `restore this version` is an ordinary body update, not a route of its own:
 * the store appends a version whenever the body actually changes, so writing
 * an old body back is recorded exactly like any other edit.
 */
function LibraryVersions({
  itemId,
  onRestored,
}: {
  itemId: number
  onRestored: () => void
}) {
  const {
    data: versions,
    error,
    refetch,
  } = useFetch(() => listLibraryVersions(itemId), `library-versions-${itemId}`)
  // The version the panel is showing, by id — `null` means the newest, which
  // is also what a version the list no longer carries falls back to (a restore
  // appends one, and the selection is made before that).
  const [selected, setSelected] = useState<number | null>(null)
  const [tab, setTab] = useState<'diff' | 'full'>('diff')
  const [restoring, setRestoring] = useState(false)
  const [restoreError, setRestoreError] = useState<string | null>(null)

  if (error) return <p className="error">{error}</p>
  if (!versions) return <p className="muted">Loading…</p>
  if (versions.length === 0) return <p className="muted">No history yet.</p>

  const entries = historyEntries(versions)
  const entry = entries.find((e) => e.version.id === selected) ?? entries[0]

  function restore() {
    setRestoring(true)
    setRestoreError(null)
    updateLibraryItem(itemId, { body: entry.version.body }).then(
      () => {
        setRestoring(false)
        refetch()
        onRestored()
      },
      (err: unknown) => {
        setRestoring(false)
        setRestoreError(err instanceof Error ? err.message : String(err))
      },
    )
  }

  return (
    <div className="library-history">
      <ul className="library-history-list">
        {entries.map((e) => (
          <li key={e.version.id}>
            <button
              type="button"
              className={
                e.version.id === entry.version.id
                  ? 'library-history-version selected'
                  : 'library-history-version'
              }
              onClick={() => {
                setSelected(e.version.id)
                setRestoreError(null)
              }}
            >
              <span>
                {e.version.created_at}
                <span className="muted library-history-source">{e.sourceLabel}</span>
              </span>
              {e.added !== null && e.removed !== null && (
                <span className="library-history-counts">
                  <span className="library-diff-added">+{e.added}</span>
                  <span className="library-diff-removed">-{e.removed}</span>
                </span>
              )}
            </button>
          </li>
        ))}
      </ul>
      <div className="library-history-detail">
        <div className="library-history-tabs">
          <button
            type="button"
            className={tab === 'diff' ? 'selected' : undefined}
            onClick={() => setTab('diff')}
          >
            diff vs previous
          </button>
          <button
            type="button"
            className={tab === 'full' ? 'selected' : undefined}
            onClick={() => setTab('full')}
          >
            full text
          </button>
          <button type="button" disabled={restoring} onClick={restore}>
            {restoring ? 'restoring…' : 'restore this version'}
          </button>
        </div>
        {restoreError !== null && <p className="error">{restoreError}</p>}
        {tab === 'diff' && entry.diff === null && (
          <p className="muted">Initial version — nothing before it, so the whole body follows.</p>
        )}
        {tab === 'diff' && entry.diff !== null ? (
          <pre className="library-sync-difflines">
            {entry.diff.map((line, i) => (
              <div key={i} className={diffLineClass(line)}>
                <span className="library-diff-mark">{diffMark(line)}</span>
                {line.text}
              </div>
            ))}
          </pre>
        ) : (
          <pre className="library-version-body">{entry.version.body}</pre>
        )}
      </div>
    </div>
  )
}

/**
 * Every stored hook row's registration state, read in one pass so the list can
 * badge each row without each row owning a fetch of its own.
 *
 * A row whose status cannot be read is simply **absent** from the result
 * rather than failing the batch: an unparseable `settings.json` in one project
 * must not cost the whole page its badges. An array rather than a `Map`
 * because `useFetch` drops a no-op poll by serializing the result, and every
 * `Map` serializes to the same `{}` — which would make a refetch after a write
 * invisible.
 */
function loadHookStatuses(
  refs: HookRef[],
): Promise<{ ref: HookRef; status: LibraryHookStatus }[]> {
  return Promise.all(
    refs.map((ref) =>
      getLibraryHook(ref).then(
        (status) => ({ ref, status }),
        () => null,
      ),
    ),
  ).then((all) => all.filter((s) => s !== null))
}

/**
 * A hook row's one-click on/off (naru task 2704): on registers every
 * registration the hook's header declares, off removes every registration of
 * it. Shown only for a hook that declares some; the switch reads its state
 * off the list's refetch, never the response, like the panel.
 */
function LibraryHookSwitch({
  hookRef,
  name,
  status,
  onChanged,
}: {
  hookRef: HookRef
  name: string
  status: LibraryHookStatus
  onChanged: () => void
}) {
  const [pending, setPending] = useState(false)
  const [error, setError] = useState<string | null>(null)
  const declared = defaultsLabel(status)
  if (declared === null) return null
  const on = status.registered
  function flip() {
    setPending(true)
    setError(null)
    const write = on ? unregisterLibraryHook(hookRef) : registerLibraryHook(hookRef)
    write.then(
      () => {
        setPending(false)
        onChanged()
      },
      (err: unknown) => {
        setPending(false)
        setError(err instanceof Error ? err.message : String(err))
      },
    )
  }
  return (
    <span className="library-hook-switch">
      <button
        type="button"
        role="switch"
        aria-checked={on}
        aria-label={`${on ? 'Turn off' : 'Turn on'} ${name}`}
        title={on ? `On: ${hookBadgeLabel(status)}` : `Off. Turning on registers ${declared}`}
        className="gest-switch"
        disabled={pending}
        onClick={flip}
      />
      <span className="muted library-meta">{on ? 'on' : 'off'} · {declared}</span>
      {error !== null && <span className="error">{error}</span>}
    </span>
  )
}

/**
 * Every hook command wired from outside `.claude/hooks/`, across the user's
 * settings file and every project's that has a local path (mesa task 1128).
 * One read per scope, in a batch, a scope whose file cannot be read (a
 * settings.json mesa refuses to parse) dropped rather than failing the rest
 * — `loadHookStatuses`'s posture.
 */
function loadOrphanHooks(projects: Project[] | null): Promise<LibraryOrphanHook[]> {
  return Promise.all(
    orphanScopesFor(projects).map((s) =>
      listOrphanHooks(s.scope, s.project_id).then(
        (rows) => rows,
        () => [] as LibraryOrphanHook[],
      ),
    ),
  ).then((all) => all.flat())
}

/**
 * The scripts settings.json runs from outside `.claude/hooks/` (mesa task
 * 1128), each with an offer to adopt it: move it in, rewrite the command(s)
 * naming it, create the library row. Nothing moves on a read; the press is
 * the user's explicit act, and the button is disabled with the reason
 * whenever the server says the move would be refused.
 */
function LibraryOrphanHooks({
  rows,
  projects,
  onAdopted,
}: {
  rows: LibraryOrphanHook[]
  projects: Project[] | null
  onAdopted: () => void
}) {
  const [adopting, setAdopting] = useState<string | null>(null)
  const [adoptError, setAdoptError] = useState<{ key: string; message: string } | null>(null)

  function adopt(row: LibraryOrphanHook) {
    const key = orphanKey(row)
    setAdopting(key)
    setAdoptError(null)
    adoptLibraryHook(row.scope, row.project_id, row.path).then(
      () => {
        setAdopting(null)
        onAdopted()
      },
      (err) => {
        setAdopting(null)
        setAdoptError({ key, message: err instanceof Error ? err.message : String(err) })
      },
    )
  }

  return (
    <section className="library-group library-orphans">
      <h2 className="library-group-title">Hooks outside .claude/hooks</h2>
      <p className="muted">
        These scripts are wired in a <code>settings.json</code> but live outside{' '}
        <code>.claude/hooks/</code>, so the library cannot see them. Adopting one moves the
        script in and rewrites the command(s) naming it; nothing moves until you press.
      </p>
      <ul className="card-list library-list">
        {rows.map((row) => {
          const key = orphanKey(row)
          const disabled = orphanAdoptDisabledReason(row)
          return (
            <li key={key} className="library-item">
              <div className="library-item-row">
                <div className="library-item-head">
                  <span className="library-name">{row.name}</span>
                  <span className="muted library-meta">{orphanScopeLabel(row, projects)}</span>
                  <span className="muted library-meta library-path" title={row.path}>
                    {row.path}
                  </span>
                  {!row.exists && (
                    <span className="library-badge library-orphan-missing">missing on disk</span>
                  )}
                </div>
                <div className="library-actions">
                  <button
                    type="button"
                    disabled={disabled !== null || adopting === key}
                    title={disabled ?? orphanAdoptLabel(row)}
                    onClick={() => adopt(row)}
                  >
                    {adopting === key ? 'adopting…' : 'adopt'}
                  </button>
                </div>
              </div>
              <ul className="library-hook-regs">
                {row.registrations.map((reg, i) => (
                  <li key={`${reg.event}-${reg.matcher}-${i}`} className="library-hook-reg">
                    <span className="library-hook-event">{registrationLabel(reg)}</span>
                    <code className="library-hook-command" title={reg.command}>
                      {reg.command}
                    </code>
                  </li>
                ))}
              </ul>
              {disabled !== null && <p className="muted library-orphan-reason">{disabled}</p>}
              {adoptError?.key === key && <p className="error">{adoptError.message}</p>}
            </li>
          )
        })}
      </ul>
    </section>
  )
}

/**
 * Where one hook item is wired into `.claude/settings.json`, and the controls
 * that wire it (mesa task 1115): a hook file on disk does nothing until Claude
 * Code is told to run it.
 *
 * Every write answers with the whole status, and the panel reads its state off
 * the list's own refetch rather than the response — so what it renders is what
 * the settings file now says, never what the request asked for. Both writes
 * are idempotent on the server, which is why nothing here guards against
 * enabling something twice.
 */
function LibraryHookPanel({
  itemId,
  status,
  onChanged,
}: {
  itemId: number
  status: LibraryHookStatus
  onChanged: () => void
}) {
  // The event opens on no choice rather than the first of the nine: which
  // event a hook belongs to is the whole decision, and a pre-picked one is a
  // decision the form made for the reader.
  const [event, setEvent] = useState('')
  const [matcher, setMatcher] = useState('')
  const [pending, setPending] = useState(false)
  const [error, setError] = useState<string | null>(null)

  const invalid = enableError(event, matcher)
  const registrations = displayRegistrations(status)

  function run(write: Promise<unknown>, done?: () => void) {
    setPending(true)
    setError(null)
    write.then(
      () => {
        setPending(false)
        done?.()
        onChanged()
      },
      (err: unknown) => {
        setPending(false)
        setError(err instanceof Error ? err.message : String(err))
      },
    )
  }

  function enable(e: React.FormEvent) {
    e.preventDefault()
    if (invalid !== null) return
    run(registerLibraryHook(itemId, event, matcherPayload(matcher)), () => {
      setEvent('')
      setMatcher('')
    })
  }

  return (
    <div className="library-hooks">
      <p className="muted">
        Registered in <code>{status.settings_path}</code> as{' '}
        <code>{status.command}</code>
      </p>

      {registrations.length === 0 ? (
        <p className="muted">
          Not registered — the file is in your library, but Claude Code never
          runs it.
        </p>
      ) : (
        <ul className="library-hook-regs">
          {registrations.map((reg, i) => (
            <li key={`${reg.event}-${reg.matcher}-${i}`} className="library-hook-reg">
              <span className="library-hook-event">{reg.event}</span>
              <span className="muted library-meta library-hook-matcher" title={reg.matcher}>
                matcher {matcherText(reg.matcher) ?? reg.matcher}
              </span>
              <code className="library-hook-command" title={reg.command}>
                {reg.command}
              </code>
              <button
                type="button"
                disabled={pending}
                onClick={() => run(unregisterLibraryHook(itemId, reg.event, reg.matcher))}
              >
                disable
              </button>
            </li>
          ))}
        </ul>
      )}

      <form className="library-hook-form" onSubmit={enable}>
        <label>
          Event{' '}
          <select value={event} onChange={(e) => setEvent(e.target.value)}>
            <option value="">choose an event…</option>
            {status.events.map((name) => (
              <option key={name} value={name}>
                {name}
              </option>
            ))}
          </select>
        </label>
        <input
          type="text"
          value={matcher}
          placeholder="matcher — blank for every tool"
          onChange={(e) => setMatcher(e.target.value)}
        />
        <button type="submit" disabled={pending || invalid !== null}>
          {pending ? 'saving…' : 'enable'}
        </button>
      </form>
      {invalid !== null && event !== '' && <span className="error">{invalid}</span>}
      {error !== null && <span className="error">{error}</span>}
    </div>
  )
}

/**
 * The comparison half of a resolvable row: when the two sides last changed,
 * the diff (or both whole bodies, one click away), and the picker. Shared by
 * the Sync modal and the Import modal (mesa task 1292) — two surfaces asking
 * the same question of two bodies, so they ask it with one component rather
 * than a second implementation that drifts.
 *
 * `sideLabels` maps the wire's own two side names — a `LibraryDiffLine` is
 * always `mesa-only`/`disk-only` whatever the pair actually is — onto the
 * words this caller shows. Everything else is the caller's: the choices and
 * their labels, the orientation, and the placeholder for a side with no body.
 */
function LibraryDiffPick({
  groupName,
  sideLabels,
  mesaBody,
  diskBody,
  diff,
  orientation,
  dates,
  choices,
  choice,
  onChoice,
  hunks = false,
}: {
  // A composite, never a path or an index: native HTML radio grouping is
  // keyed by `name` alone, so two rows sharing one would silently uncheck
  // each other's picks.
  groupName: string
  sideLabels: { mesa: string; disk: string }
  mesaBody: string
  diskBody: string
  diff: LibraryDiffLine[] | null
  orientation: DiffOrientation
  dates: string | null
  choices: readonly { value: string; label: string }[]
  choice: string
  onChoice: (choice: string) => void
  // Sync shows only the changed hunks and never the whole bodies of a row
  // that has a diff; Import keeps the full diff and the bodies toggle.
  hunks?: boolean
}) {
  // The diff is the default view for a row that has one; the whole bodies
  // stay one click away, since a diff hides the lines both sides agree on and
  // sometimes the agreement is what needs reading.
  const [showBodies, setShowBodies] = useState(false)
  return (
    <>
      {dates !== null && <p className="library-sync-dates muted">{dates}</p>}
      {diff !== null && !hunks && (
        <button
          type="button"
          className="library-sync-view-toggle"
          onClick={() => setShowBodies((v) => !v)}
        >
          {showBodies ? 'show diff' : 'show both bodies'}
        </button>
      )}
      {diff !== null && (hunks || !showBodies) ? (
        <>
          <p className="library-sync-direction muted">
            {sideLabels[orientation.from]} → {sideLabels[orientation.to]}
            {' · '}
            <span className="library-diff-removed">-</span> only in{' '}
            {sideLabels[orientation.from]}
            {' · '}
            <span className="library-diff-added">+</span> only in {sideLabels[orientation.to]}
          </p>
          <pre className="library-sync-difflines">
            {(hunks ? hunksOnly(diff) : diff).map((line, i) =>
              line === null ? (
                <div key={i} className="library-diff-gap muted">
                  ⋯
                </div>
              ) : (
                <div key={i} className={diffLineClass(line, orientation)}>
                  <span className="library-diff-mark">{diffMark(line, orientation)}</span>
                  {line.text}
                </div>
              ),
            )}
          </pre>
        </>
      ) : (
        <div className="library-sync-diff">
          <div className="library-sync-side">
            <h4>{sideLabels.mesa}</h4>
            <pre>{mesaBody}</pre>
          </div>
          <div className="library-sync-side">
            <h4>{sideLabels.disk}</h4>
            <pre>{diskBody}</pre>
          </div>
        </div>
      )}
      {choices.length > 0 && (
        <div className="library-sync-choice">
          {choices.map((c) => (
            <label key={c.value}>
              <input
                type="radio"
                name={groupName}
                checked={choice === c.value}
                onChange={() => onChoice(c.value)}
              />
              {c.label}
            </label>
          ))}
        </div>
      )}
    </>
  )
}

/** The Sync modal's three choices, in the order it has always offered them.
 * The label *is* the wire word here — `mesa`/`disk`/`skip` are what the
 * modal has always shown. */
const SYNC_CHOICES = [
  { value: 'mesa', label: 'mesa' },
  { value: 'disk', label: 'disk' },
  { value: 'skip', label: 'skip' },
] as const

/** One resolvable row inside the Sync modal: the status badge, an explainer
 * sentence, and the shared comparison half below it. */
function LibrarySyncRowView({
  rowKey: key,
  row,
  choice,
  onChoose,
}: {
  // A composite, not `row.path`: the backend scan is not guaranteed to keep
  // paths unique across rows (mesa task 919's QA), and a bare path here would
  // let two same-path rows' radios interfere with each other (native HTML
  // radio grouping is keyed by `name` alone).
  rowKey: string
  row: LibrarySyncRow
  choice: 'mesa' | 'disk' | 'skip'
  onChoose: (choice: 'mesa' | 'disk' | 'skip') => void
}) {
  return (
    <li className="library-sync-row">
      <div className="library-sync-row-head">
        <span className="library-sync-path">{row.path}</span>
        <span className={`library-sync-status library-sync-status-${row.status}`}>
          {statusLabel(row.status)}
        </span>
      </div>
      <p className="muted">{statusExplains(row.status)}</p>
      <LibraryDiffPick
        groupName={`sync-${key}`}
        sideLabels={{ mesa: 'mesa', disk: 'disk' }}
        mesaBody={row.mesa_body ?? '(not in mesa)'}
        diskBody={row.disk_body ?? '(no file)'}
        diff={hasDiff(row) ? row.diff : null}
        // Read from the side the pick overwrites to the pick itself, or older
        // → newer while nothing is picked (mesa task 1151) — recomputed from
        // `choice` on every render, so a radio change turns the diff around
        // at once.
        orientation={diffOrientation(row, choice)}
        dates={changeDatesLabel(row)}
        hunks
        choices={SYNC_CHOICES}
        choice={choice}
        onChoice={(c) => onChoose(c as 'mesa' | 'disk' | 'skip')}
      />
    </li>
  )
}

/** The Sync modal: a per-project scope picker, the scan, and the batch
 * apply. No automatic merging anywhere — every row that needs one gets an
 * explicit mesa/disk/skip pick before Apply is enabled. */
function LibrarySyncModal({
  projects,
  onClose,
  onApplied,
}: {
  projects: Project[]
  onClose: () => void
  onApplied: () => void
}) {
  const [projectId, setProjectId] = useState('')
  const {
    data: rows,
    error,
    refetch,
  } = useFetch(
    () => getLibrarySync(projectId === '' ? undefined : Number(projectId)),
    `library-sync-${projectId}`,
  )
  const [choices, setChoices] = useState<Record<string, 'mesa' | 'disk' | 'skip'>>({})
  const [applying, setApplying] = useState(false)
  const [results, setResults] = useState<LibrarySyncResult[] | null>(null)
  const [applyError, setApplyError] = useState<string | null>(null)

  const attention = (rows ?? []).filter(needsAttention)
  const counts = summarize(rows ?? [])

  function apply() {
    if (rows === null) return
    setApplying(true)
    setApplyError(null)
    applyLibrarySync(projectId === '' ? null : Number(projectId), resolutionsFor(rows, choices))
      .then((res) => {
        setApplying(false)
        setResults(res)
        setChoices({})
        refetch()
        onApplied()
      })
      .catch((err: unknown) => {
        setApplying(false)
        setApplyError(err instanceof Error ? err.message : String(err))
      })
  }

  return (
    <div className="create-task-backdrop" onClick={onClose}>
      <div
        className="create-task-modal library-sync-modal"
        onClick={(e) => e.stopPropagation()}
      >
        <div className="panel-head library-sync-head">
          {rows && attention.length > 0 ? (
            <button type="button" disabled={applying} onClick={apply}>
              {applying ? 'applying…' : 'apply'}
            </button>
          ) : (
            <span />
          )}
          <h2>Sync library</h2>
          <button type="button" onClick={onClose}>
            close
          </button>
        </div>

        <label className="library-sync-project-picker">
          Project{' '}
          <select value={projectId} onChange={(e) => setProjectId(e.target.value)}>
            <option value="">user-scoped only</option>
            {projects.map((p) => (
              <option key={p.id} value={p.id}>
                {p.name}
              </option>
            ))}
          </select>
        </label>

        {error ? (
          <p className="error">{error}</p>
        ) : !rows ? (
          <p className="muted">Scanning…</p>
        ) : attention.length === 0 ? (
          <p className="muted">Everything is in sync ({counts['in-sync']} file(s)).</p>
        ) : (
          <>
            <p className="muted">
              {attention.length} file(s) need a decision, {counts['in-sync']} already in sync.
            </p>
            <ul className="library-sync-list">
              {attention.map((row, i) => (
                <LibrarySyncRowView
                  key={rowKey(row, i)}
                  rowKey={rowKey(row, i)}
                  row={row}
                  choice={choices[row.path] ?? defaultChoice(row)}
                  onChoose={(choice) => setChoices({ ...choices, [row.path]: choice })}
                />
              ))}
            </ul>
          </>
        )}
        {applyError !== null && <span className="error">{applyError}</span>}
        {results !== null && (
          <ul className="library-sync-results">
            {results.map((r, i) => (
              <li key={`${r.path}-${i}`} className={r.error !== null ? 'error' : ''}>
                {r.path}: {r.choice} — {resultLabel(r)}
              </li>
            ))}
          </ul>
        )}
      </div>
    </div>
  )
}

/** One row inside the Import modal: the item's name, its preview status, an
 * explainer, and — for a real conflict only — the shared comparison half with
 * the keep-local/take-imported picker. */
function LibraryImportRowView({
  rowKey: key,
  row,
  exportedAt,
  choice,
  onChoose,
}: {
  rowKey: string
  row: LibraryImportRow
  exportedAt: string
  choice: ImportChoice
  onChoose: (choice: ImportChoice) => void
}) {
  const pickable = isPickable(row)
  return (
    <li className="library-sync-row">
      <div className="library-sync-row-head">
        <span className="library-sync-path">{row.name}</span>
        <span className={`library-sync-status library-sync-status-${row.status}`}>
          {importStatusLabel(row.status)}
        </span>
      </div>
      {row.status === 'unresolvable' ? (
        // Nothing here to compare against and nothing to pick: the item never
        // resolved to a row, and importing it would fail the same way. The
        // status says that; `error` says why, so it is what gets rendered.
        <p className="error">{row.error}</p>
      ) : (
        <>
          <p className="muted">{importStatusExplains(row.status)}</p>
          <LibraryDiffPick
            groupName={`import-${key}`}
            sideLabels={{ mesa: 'local', disk: 'imported' }}
            mesaBody={row.local_body ?? '(not in your library)'}
            diskBody={row.bundle_body}
            diff={row.diff !== null && row.diff.length > 0 ? row.diff : null}
            // Read toward the pick, the rule the sync modal follows.
            orientation={importOrientation(choice)}
            dates={importDatesLabel(row, exportedAt)}
            choices={pickable ? IMPORT_CHOICES : []}
            choice={choice}
            onChoice={(c) => onChoose(c as ImportChoice)}
          />
        </>
      )}
    </li>
  )
}

/** The Import modal (mesa task 1292): the server's preview of what this
 * bundle would meet here, and a per-item pick for every real conflict. No
 * automatic merging, exactly as a sync does not merge — the modal shows both
 * bodies and the user picks a side. A row nobody touches keeps the local
 * body, which is what the batch-wide `on_conflict: skip` default this
 * replaced always did. */
function LibraryImportModal({
  bundle,
  rows,
  onClose,
  onImported,
}: {
  bundle: LibraryBundle
  rows: LibraryImportRow[]
  onClose: () => void
  onImported: () => void
}) {
  const [choices, setChoices] = useState<Record<string, ImportChoice>>({})
  const [importing, setImporting] = useState(false)
  const [results, setResults] = useState<LibraryImportResult[] | null>(null)
  const [importError, setImportError] = useState<string | null>(null)

  const conflicts = rows.filter(isPickable)

  function apply() {
    setImporting(true)
    setImportError(null)
    // `skip` is the fallback for an item no resolution names — every
    // conflicting row sends one, so this only ever governs a row the server
    // resolved differently from the preview (a row created since it was read).
    importLibrary(bundle, 'skip', importResolutionsFor(rows, choices))
      .then((res) => {
        setImporting(false)
        setResults(res)
        onImported()
      })
      .catch((err: unknown) => {
        setImporting(false)
        setImportError(err instanceof Error ? err.message : String(err))
      })
  }

  /** Every conflicting row at once — the two ends the old batch-wide
   * `on_conflict` select offered, kept as a starting point rather than as the
   * only answer. */
  function chooseAll(choice: ImportChoice) {
    const next: Record<string, ImportChoice> = {}
    rows.forEach((row, i) => {
      if (isPickable(row)) next[importRowKey(row, i)] = choice
    })
    setChoices(next)
  }

  return (
    <div className="create-task-backdrop" onClick={onClose}>
      <div
        className="create-task-modal library-sync-modal"
        onClick={(e) => e.stopPropagation()}
      >
        <div className="panel-head">
          <h2>Import library</h2>
          <button type="button" onClick={onClose}>
            close
          </button>
        </div>

        <p className="muted">{summarizePreview(rows)}</p>

        {conflicts.length > 0 && results === null && (
          <div className="library-sync-choice">
            <button type="button" onClick={() => chooseAll('skip')}>
              keep all local
            </button>
            <button type="button" onClick={() => chooseAll('replace')}>
              take all imported
            </button>
          </div>
        )}

        <ul className="library-sync-list">
          {rows.map((row, i) => (
            <LibraryImportRowView
              key={importRowKey(row, i)}
              rowKey={importRowKey(row, i)}
              row={row}
              exportedAt={bundle.exported_at}
              choice={choices[importRowKey(row, i)] ?? defaultImportChoice()}
              onChoose={(choice) =>
                setChoices({ ...choices, [importRowKey(row, i)]: choice })
              }
            />
          ))}
        </ul>

        {results === null && (
          <div className="inline-edit-actions">
            <button type="button" disabled={importing} onClick={apply}>
              {importing ? 'importing…' : 'import'}
            </button>
          </div>
        )}
        {importError !== null && <span className="error">{importError}</span>}
        {results !== null && (
          <>
            <p className="muted">{summarizeImport(results)}</p>
            <ul className="library-sync-results">
              {results.map((r, i) => (
                <li key={`${r.name}-${i}`} className={r.error !== null ? 'error' : ''}>
                  {r.name}: {r.status}
                  {r.error !== null && ` — ${r.error}`}
                </li>
              ))}
            </ul>
          </>
        )}
      </div>
    </div>
  )
}

/**
 * The Library's Claude Code tab: agents, skills, hooks, prompts and CLAUDE.md
 * files, stored in mesa and synced against `.claude` file by file (mesa task
 * 919). A project-scoped item binds a project, but the page itself lives above
 * projects.
 */
function LibraryItemsTab({ onOpenPanel }: { onOpenPanel?: (itemKey: string, label: string) => void }) {
  // Bumped after a revoke so the row re-reads the browser's grant store.
  const [, setGrantTick] = useState(0)
  const { data: items, error, refetch } = useFetch(() => listLibrary(), 'library')
  const { data: projects } = useFetch(() => listProjects(), 'library-projects')

  // `null` = no form open; `'new'` = the create form; a string = editing that
  // item (`itemKey`, since a built-in has no numeric id).
  const [editing, setEditing] = useState<string | 'new' | null>(null)
  // An agent's model dropdown (naru task 1911): the row being written, and the
  // last refusal (e.g. the file was edited on disk since the last sync).
  const [modelBusy, setModelBusy] = useState<string | null>(null)
  const [modelError, setModelError] = useState<string | null>(null)
  function changeModel(item: LibraryItem, model: string | null) {
    setModelBusy(itemKey(item))
    setModelError(null)
    // An unshadowed built-in has no row to write: fork it (body unchanged)
    // first, then set the model on the fork.
    const row =
      item.id !== null
        ? Promise.resolve(item)
        : forkLibraryItem(item.builtin_id!, item.body, item.export_command)
    row
      .then((r) => setLibraryModel(r.id!, model))
      .then(
        () => {
          setModelBusy(null)
          refetch()
        },
        (err: unknown) => {
          setModelBusy(null)
          setModelError(err instanceof Error ? err.message : String(err))
          refetch()
        },
      )
  }
  const [showingVersions, setShowingVersions] = useState<string | null>(null)
  const [showingDiff, setShowingDiff] = useState<string | null>(null)
  const [showingHooks, setShowingHooks] = useState<string | null>(null)
  // The "differs from built-in" review under a flagged fork (mesa task 1349).
  const [showingReview, setShowingReview] = useState<string | null>(null)
  const [syncing, setSyncing] = useState(false)

  // Hook registrations (mesa task 1115) — one read per stored hook row, in a
  // single batch keyed on the ids, so the badge is on the row before anything
  // is opened. Refetched after every register/unregister: the page renders the
  // settings file's state, never the request's.
  const hookRefs = hookRefsFor(items)
  const { data: hookStatuses, refetch: refetchHooks } = useFetch(
    () => loadHookStatuses(hookRefs),
    `library-hooks-${hookRefs.join(',')}`,
  )
  const hookStatusByRef = new Map((hookStatuses ?? []).map((h) => [h.ref, h.status]))
  // Hook scripts wired from outside `.claude/hooks/` (mesa task 1128), read
  // per settings file the page knows of. Refetched after an adoption along
  // with the items and the registrations, since all three change at once.
  const orphanScopeKey = orphanScopesFor(projects)
    .map((s) => `${s.scope}:${s.project_id ?? ''}`)
    .join(',')
  const { data: orphanHooks, refetch: refetchOrphans } = useFetch(
    () => loadOrphanHooks(projects),
    `library-orphans-${orphanScopeKey}`,
  )
  // The row being forked so its panel can open, by `itemKey` — the shipped
  // `stop-notify` is an unshadowed built-in with no id, and the route needs
  // one, so pressing `hooks` on it forks it exactly as editing it would and
  // opens the panel against the row that creates (whose key is a different
  // one, hence `itemKey(created)` rather than the key pressed).
  const [forkingHooks, setForkingHooks] = useState<string | null>(null)
  // Keyed by the row it was pressed from, so a failure is reported on that row
  // rather than on every built-in hook in the list.
  const [hookForkError, setHookForkError] = useState<{ key: string; message: string } | null>(null)

  function toggleHooks(item: LibraryItem, key: string) {
    setHookForkError(null)
    if (showingHooks === key) {
      setShowingHooks(null)
      return
    }
    if (item.id !== null) {
      setShowingHooks(key)
      return
    }
    setForkingHooks(key)
    forkLibraryItem(item.builtin_id!, item.body).then(
      (created) => {
        setForkingHooks(null)
        setShowingHooks(itemKey(created))
        refetch()
      },
      (err: unknown) => {
        setForkingHooks(null)
        setHookForkError({ key, message: err instanceof Error ? err.message : String(err) })
      },
    )
  }

  // Export/import (mesa task 963). The page itself is unscoped (there is no
  // page-level project picker — `listLibrary()` above already reads only
  // user-scope rows plus built-ins), so export follows suit and never sends
  // `?project=`.
  // Import is a preview then a per-item pick (mesa task 1292), not a
  // batch-wide policy: the chosen file is parsed here, previewed by the
  // server — whose matching rule is the one the apply will actually use —
  // and handed to the modal. `null` = no import in flight.
  const [importing, setImporting] = useState(false)
  const [bundleError, setBundleError] = useState<string | null>(null)
  const [preview, setPreview] = useState<
    { bundle: LibraryBundle; rows: LibraryImportRow[] } | null
  >(null)
  const importInputRef = useRef<HTMLInputElement>(null)

  function handleExport() {
    setBundleError(null)
    exportLibrary().then(
      (bundle) => {
        const blob = new Blob([JSON.stringify(bundle, null, 2)], { type: 'application/json' })
        const url = URL.createObjectURL(blob)
        const a = document.createElement('a')
        a.href = url
        a.download = bundleFilename(new Date())
        a.click()
        URL.revokeObjectURL(url)
      },
      (err: unknown) => setBundleError(err instanceof Error ? err.message : String(err)),
    )
  }

  function handleImportFile(e: React.ChangeEvent<HTMLInputElement>) {
    const file = e.target.files?.[0] ?? null
    e.target.value = ''
    if (file === null) return
    setBundleError(null)
    setImporting(true)
    file.text().then((text) => {
      // Client-side shape validation first: a file that is not a bundle at
      // all is caught here rather than travelling to the server to be refused.
      const parsed = parseBundle(text)
      if ('error' in parsed) {
        setImporting(false)
        setBundleError(parsed.error)
        return
      }
      previewLibraryImport(parsed.bundle).then(
        (rows) => {
          setImporting(false)
          setPreview({ bundle: parsed.bundle, rows })
        },
        (err: unknown) => {
          setImporting(false)
          setBundleError(err instanceof Error ? err.message : String(err))
        },
      )
    })
  }

  // A user row that collides by name with a built-in is the one the file on
  // disk answers to — the built-in behind it folds into a badge on that row
  // rather than a second row saying the same name.
  const folded = foldOverrides(items ?? [])
  const grouped = LIBRARY_KINDS.map((kind) => ({
    kind,
    items: folded.items.filter((i) => i.kind === kind),
  })).filter((g) => g.items.length > 0)

  // Which cards have something open under them (mesa task 1117). The card
  // carries the class rather than CSS deriving it with `:has()`, because the
  // four panels are four independent pieces of state the page already holds —
  // and the dimming of the rest is page-wide, which no ancestor selector
  // reaches anyway. `editing === 'new'` opens the create form above the list,
  // not a card, so it opens nothing here.
  const openKeys = new Set(
    [
      editing === 'new' ? null : editing,
      showingVersions,
      showingDiff,
      showingHooks,
      showingReview,
    ].filter((k): k is string => k !== null),
  )

  return (
    <div className="library-page">
      <p className="muted">
        Agents, skills, hooks, prompts and CLAUDE.md files, stored here and
        synced against your <code>.claude</code> directory file by file. Naru
        never merges automatically — a sync always shows both sides and asks
        you to pick. A prompt is reachable from a hook template as{' '}
        <code>{'{prompt:<name>}'}</code>, and can also be a slash command.
      </p>

      <div className="task-actions">
        <button type="button" onClick={() => setEditing('new')}>
          + new item
        </button>
        <button type="button" onClick={() => setSyncing(true)}>
          sync
        </button>
        <button type="button" onClick={handleExport}>
          export
        </button>
        <button
          type="button"
          disabled={importing}
          onClick={() => importInputRef.current?.click()}
        >
          {importing ? 'reading…' : 'import'}
        </button>
        <input
          ref={importInputRef}
          type="file"
          accept="application/json"
          hidden
          onChange={handleImportFile}
        />
      </div>

      {bundleError !== null && <p className="error">{bundleError}</p>}
      {modelError !== null && <p className="error">{modelError}</p>}

      {preview !== null && (
        <LibraryImportModal
          bundle={preview.bundle}
          rows={preview.rows}
          onClose={() => setPreview(null)}
          onImported={refetch}
        />
      )}

      {editing === 'new' && (
        <LibraryForm
          item={null}
          projects={projects ?? []}
          onClose={() => setEditing(null)}
          onSaved={() => {
            setEditing(null)
            refetch()
          }}
        />
      )}

      {error ? (
        <p className="error">{error}</p>
      ) : !items ? (
        <p className="muted">Loading…</p>
      ) : grouped.length === 0 ? (
        <p className="muted">No library items yet.</p>
      ) : (
        grouped.map((g) => (
          <section key={g.kind} className="library-group">
            <h2 className="library-group-title">{kindLabel(g.kind)}</h2>
            <ul
              className={
                openKeys.size > 0 ? 'card-list library-list has-open' : 'card-list library-list'
              }
            >
              {g.items.map((item) => {
                const key = itemKey(item)
                const overridden = folded.overriddenBody.get(key)
                const hookRef = hookRefFor(item)
                const hookStatus = hookRef !== null ? hookStatusByRef.get(hookRef) : undefined
                const review = builtinReview(item)
                const model = item.kind === 'agent' ? modelPill(item.body) : null
                return (
                  <li
                    key={key}
                    className={openKeys.has(key) ? 'library-item open' : 'library-item'}
                  >
                    <div className="library-item-row">
                      <div className="library-item-head">
                        <span className="library-name">{item.name}</span>
                        <span className="muted library-meta">
                          {scopeLabel(item.scope)}
                          {item.scope === 'project' &&
                            item.project_id !== null &&
                            ` · ${projects?.find((p) => p.id === item.project_id)?.name ?? `project ${item.project_id}`}`}
                        </span>
                        {item.path !== null && (
                          <span className="muted library-meta library-path">{item.path}</span>
                        )}
                        {item.kind === 'prompt' && (
                          // The placeholder form a hook template splices this
                          // prompt in by (mesa task 1138), as selectable text —
                          // the row is where someone looks it up.
                          <code className="library-meta library-placeholder">
                            {promptPlaceholder(item.name)}
                          </code>
                        )}
                        {model !== null && (
                          // A dropdown, not a pill (naru task 1911): choosing applies at
                          // once to the stored body and the agent file on disk. An
                          // unshadowed built-in is forked first.
                          <select
                            className={`library-badge library-model-badge library-model-${model.family}`}
                            title={`model: ${model.label}`}
                            aria-label={`model of ${item.name}`}
                            value={modelSelectValue(item.body)}
                            disabled={modelBusy === key}
                            onClick={(e) => e.stopPropagation()}
                            onChange={(e) => changeModel(item, modelFromSelect(e.target.value))}
                          >
                            <option value="">inherit</option>
                            {modelChoices(item.body).map((m) => (
                              <option key={m} value={m}>
                                {m}
                              </option>
                            ))}
                          </select>
                        )}
                        {item.export_command && (
                          <span className="library-badge">slash command</span>
                        )}
                        {item.builtin && <span className="library-badge">built-in</span>}
                        {Object.keys(item.files ?? {}).length > 0 && (
                          // A skill's sibling files travel with it (mesa task 1604).
                          <span
                            className="library-badge"
                            title={Object.keys(item.files ?? {}).join('\n')}
                          >
                            +{Object.keys(item.files ?? {}).length} files
                          </span>
                        )}
                        {review !== null && (
                          <span
                            className="library-badge library-badge-alert"
                            title="This fork differs from the shipped built-in and has not been reviewed since the built-in changed or since it was linked. Use review to keep yours, take the built-in, or merge."
                          >
                            differs from built-in
                          </span>
                        )}
                        {overridden !== undefined && (
                          <span className="library-badge">overrides built-in</span>
                        )}
                        {hookStatus !== undefined && hookRef !== null && (
                          <LibraryHookSwitch
                            hookRef={hookRef}
                            name={item.name}
                            status={hookStatus}
                            onChanged={refetchHooks}
                          />
                        )}
                        {hookStatus !== undefined && (
                          <span
                            className="library-badge library-hook-badge"
                            title={hookBadgeLabel(hookStatus)}
                          >
                            {hookBadgeLabel(hookStatus)}
                          </span>
                        )}
                      </div>
                      <div className="library-actions">
                        <button
                          type="button"
                          onClick={() => setEditing(editing === key ? null : key)}
                        >
                          {editing === key ? 'close' : 'edit'}
                        </button>
                        {item.kind === 'panel' && onOpenPanel && (
                          <button
                            type="button"
                            onClick={() => onOpenPanel(key, panelTabLabel(item))}
                          >
                            open as panel
                          </button>
                        )}
                        {item.kind === 'panel' && loadGrants()[key] !== undefined && (
                          <button
                            type="button"
                            title="Forget this browser's permission grant; the panel asks again next time"
                            onClick={() => {
                              revoke(key)
                              setGrantTick((n) => n + 1)
                            }}
                          >
                            revoke
                          </button>
                        )}
                        {offersHooks(item) && (
                          <button
                            type="button"
                            disabled={forkingHooks === key}
                            onClick={() => toggleHooks(item, key)}
                          >
                            {forkingHooks === key
                              ? 'forking…'
                              : showingHooks === key
                                ? 'hide hooks'
                                : 'hooks'}
                          </button>
                        )}
                        {item.id !== null && (
                          <>
                            <button
                              type="button"
                              onClick={() =>
                                setShowingVersions(showingVersions === key ? null : key)
                              }
                            >
                              {showingVersions === key ? 'hide history' : 'history'}
                            </button>
                            {review !== null && (
                              <button
                                type="button"
                                onClick={() =>
                                  setShowingReview(showingReview === key ? null : key)
                                }
                              >
                                {showingReview === key ? 'hide review' : 'review update'}
                              </button>
                            )}
                            {overridden !== undefined && (
                              <button
                                type="button"
                                onClick={() => setShowingDiff(showingDiff === key ? null : key)}
                              >
                                {showingDiff === key ? 'hide diff' : 'diff vs built-in'}
                              </button>
                            )}

                            <ConfirmDelete
                              label="delete"
                              message={
                                item.builtin_id !== null
                                  ? 'Delete this fork? The built-in reappears unshadowed.'
                                  : 'Delete this library item?'
                              }
                              onDelete={() => deleteLibraryItem(item.id!).then(refetch)}
                            />
                          </>
                        )}
                      </div>
                    </div>
                    {showingDiff === key && overridden !== undefined && (
                      <div className="library-override-diff">
                        <p className="muted">
                          <span className="library-diff-removed">-</span> your copy{' · '}
                          <span className="library-diff-added">+</span> the built-in
                        </p>
                        <pre className="library-sync-difflines">
                          {diffLines(item.body, overridden).map((line, i) => (
                            <div key={i} className={diffLineClass(line)}>
                              <span className="library-diff-mark">{diffMark(line)}</span>
                              {line.text}
                            </div>
                          ))}
                        </pre>
                      </div>
                    )}
                    {showingReview === key && review !== null && item.id !== null && (
                      <LibraryBuiltinReview
                        key={item.updated_at ?? ''}
                        itemId={item.id}
                        kind={item.kind}
                        fork={review.fork}
                        builtin={review.builtin}
                        onResolved={() => {
                          setShowingReview(null)
                          refetch()
                        }}
                      />
                    )}
                    {editing === key && (
                      <LibraryForm
                        key={item.updated_at ?? 'builtin'}
                        item={item}
                        projects={projects ?? []}
                        onClose={() => setEditing(null)}
                        onSaved={() => {
                          setEditing(null)
                          refetch()
                        }}
                      />
                    )}
                    {showingVersions === key && item.id !== null && (
                      <LibraryVersions itemId={item.id} onRestored={refetch} />
                    )}
                    {hookForkError?.key === key && <p className="error">{hookForkError.message}</p>}
                    {showingHooks === key &&
                      item.id !== null &&
                      (hookStatus !== undefined ? (
                        <LibraryHookPanel
                          itemId={item.id}
                          status={hookStatus}
                          onChanged={refetchHooks}
                        />
                      ) : (
                        <p className="muted">
                          {hookStatuses === null
                            ? 'Loading…'
                            : 'The registration for this hook could not be read.'}
                        </p>
                      ))}
                  </li>
                )
              })}
            </ul>
          </section>
        ))
      )}

      {orphanHooks !== null && orphanHooks.length > 0 && (
        <LibraryOrphanHooks
          rows={orphanHooks}
          projects={projects}
          onAdopted={() => {
            refetch()
            refetchHooks()
            refetchOrphans()
          }}
        />
      )}

      {syncing && (
        <LibrarySyncModal
          projects={projects ?? []}
          onClose={() => setSyncing(false)}
          onApplied={refetch}
        />
      )}
    </div>
  )
}

/**
 * The Library: three tabs on `#/library[/scripts|/workflows]` (mesa task 1676,
 * `libraryTab.ts`). Claude Code is the original page; Scripts is the retired
 * Scripts page, run panes included (`#/library/scripts/runs/<id>`); Workflows
 * is the read-only cross-project list — editing a workflow stays in its
 * project. Only the active tab is mounted.
 */
export function LibraryView({
  tab,
  runId,
  onOpenPanel,
  onRoute,
}: {
  tab: LibraryTab
  runId: number | null
  /** Opens a custom panel as a dock tab; absent when the dock is not showing
   * (the phone tier), which hides the "open as panel" button. */
  onOpenPanel?: (itemKey: string, label: string) => void
  /** Set in the Library dock panel (naru task 3039): the tab and run are the
   * panel's own state, so a tab, a run or a plain click on a Library link
   * switches in place and the app's address never moves. Absent on the page,
   * where they are the hash. */
  onRoute?: (route: LibraryRoute) => void
}) {
  function go(href: string) {
    const target = onRoute ? libraryLinkTarget(href) : null
    if (target) onRoute!(target)
    // A same-document hash move, as setting `location.hash` is.
    else window.location.assign(href)
  }

  function follow(e: MouseEvent) {
    if (!onRoute || e.defaultPrevented || e.button !== 0) return
    if (e.metaKey || e.ctrlKey || e.shiftKey || e.altKey) return
    const target = libraryLinkTarget((e.target as Element).closest('a')?.getAttribute('href'))
    if (!target) return
    e.preventDefault()
    onRoute(target)
  }

  return (
    <div className="library-tabs-page" onClick={follow}>
      <h1>Library</h1>
      <div className="tabs">
        {LIBRARY_TABS.map((t) => (
          <button
            key={t}
            className={t === tab ? 'active' : ''}
            onClick={() => {
              if (t !== tab || runId !== null) go(libraryTabHref(t))
            }}
          >
            {libraryTabLabel(t)}
          </button>
        ))}
      </div>
      {tab === 'claude-code' ? (
        <LibraryItemsTab onOpenPanel={onOpenPanel} />
      ) : tab === 'scripts' ? (
        <ScriptsView runId={runId} go={go} />
      ) : (
        <WorkflowsOverview embedded />
      )}
    </div>
  )
}
