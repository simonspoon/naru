import { useState } from 'react'
import {
  addTaskNote,
  attachmentDownloadUrl,
  createAttachment,
  createTask,
  deleteAttachment,
  deleteTask,
  deleteTaskReceipt,
  getTask,
  getTaskReceipt,
  listAttachments,
  listDependencies,
  listProjects,
  listTaskNotes,
  listTasks,
  moveTask,
  regenerateTaskReceipt,
  updateTask,
  updateTaskReceipt,
} from '../api'
import { noteToSubmit, sessionLabel } from '../taskNotes'
import {
  receiptIsEmpty,
  summarizeStat,
  tickBadge,
  tickSummary,
  transcriptLabel,
} from '../receiptView'
import { parseTags } from '../tags'
import { statusLabel } from '../taskStatus'
import { formatTimestamp, timeAgo } from '../time'
import type { Attachment } from '../types/Attachment'
import type { GitCommit } from '../types/GitCommit'
import type { Priority } from '../types/Priority'
import type { Status } from '../types/Status'
import type { TaskNote } from '../types/TaskNote'
import type { TaskReceipt } from '../types/TaskReceipt'
import { useFetch } from '../useFetch'
import { ConfirmDelete } from './ConfirmDelete'
import { InlineEdit } from './InlineEdit'
import { TaskRow } from './TaskRow'

const STATUSES: Status[] = ['backlog', 'todo', 'in_progress', 'done', 'cancelled']
const PRIORITIES: Priority[] = ['low', 'medium', 'high']

function CreateSubtaskForm({
  projectId,
  parentId,
  onCreated,
}: {
  projectId: number
  parentId: number
  onCreated: () => void
}) {
  const [description, setDescription] = useState('')
  const [error, setError] = useState<string | null>(null)

  function submit(e: React.FormEvent) {
    e.preventDefault()
    createTask({
      project_id: projectId,
      description,
      parent_id: parentId,
      // Subtasks stay 'todo' by default — only the top-level Add Task button
      // and INBOX triage default to 'backlog'.
      status: 'todo',
    }).then(
      () => {
        setDescription('')
        setError(null)
        onCreated()
      },
      (err: unknown) => {
        setError(err instanceof Error ? err.message : String(err))
      },
    )
  }

  return (
    <form className="create-form" onSubmit={submit}>
      <textarea
        value={description}
        placeholder="what the subtask is — the first line becomes its name"
        required
        onChange={(e) => setDescription(e.target.value)}
      />
      <button type="submit">add subtask</button>
      {error && <span className="error">{error}</span>}
    </form>
  )
}

function formatBytes(n: number): string {
  if (n < 1024) return `${n} B`
  if (n < 1024 * 1024) return `${(n / 1024).toFixed(1)} KB`
  return `${(n / (1024 * 1024)).toFixed(1)} MB`
}

/**
 * File picker that reads the selected file client-side and POSTs it as
 * base64 JSON — never FormData/multipart (the API only accepts
 * base64-in-JSON, see `api.ts`'s `AttachmentCreate`).
 */
function AttachmentUploadForm({
  taskId,
  onUploaded,
}: {
  taskId: number
  onUploaded: () => void
}) {
  const [uploading, setUploading] = useState(false)
  const [error, setError] = useState<string | null>(null)

  function handleFile(e: React.ChangeEvent<HTMLInputElement>) {
    const file = e.target.files?.[0]
    // Reset so selecting the same file again still fires onChange.
    e.target.value = ''
    if (!file) return
    setUploading(true)
    setError(null)
    const reader = new FileReader()
    reader.onload = () => {
      // readAsDataURL yields "data:<mime>;base64,<content>" — strip the prefix.
      const dataUrl = reader.result as string
      const content_base64 = dataUrl.slice(dataUrl.indexOf(',') + 1)
      createAttachment(taskId, { filename: file.name, content_base64 }).then(
        () => {
          setUploading(false)
          onUploaded()
        },
        (err: unknown) => {
          setUploading(false)
          setError(err instanceof Error ? err.message : String(err))
        },
      )
    }
    reader.onerror = () => {
      setUploading(false)
      setError('failed to read file')
    }
    reader.readAsDataURL(file)
  }

  return (
    <p className="create-form">
      <input type="file" onChange={handleFile} disabled={uploading} />
      {uploading && <span className="muted"> uploading…</span>}
      {error && <span className="error"> {error}</span>}
    </p>
  )
}

function AttachmentRow({
  attachment,
  onDeleted,
}: {
  attachment: Attachment
  onDeleted: () => void
}) {
  const url = attachmentDownloadUrl(attachment.id)
  return (
    <li>
      <span className="attachment-name">{attachment.filename}</span>{' '}
      <span className="muted">
        {formatBytes(attachment.size_bytes)}
        {attachment.content_type && ` · ${attachment.content_type}`}
      </span>
      <div className="task-controls">
        <a href={url} download={attachment.filename}>
          download
        </a>
        <ConfirmDelete
          label="delete"
          message={`Delete "${attachment.filename}"?`}
          onDelete={() => deleteAttachment(attachment.id).then(onDeleted)}
        />
      </div>
      {attachment.content_type?.startsWith('image/') && (
        <img
          className="attachment-preview"
          src={url}
          alt={attachment.filename}
        />
      )}
    </li>
  )
}

function ReceiptCommitRow({ commit }: { commit: GitCommit }) {
  return (
    <li>
      <span className="badge git-status-badge">{commit.short_hash}</span>
      <span className="git-file-path">{commit.subject}</span>
      <div className="muted git-file-label">
        {commit.author} · {commit.date}
      </div>
    </li>
  )
}

/**
 * A task's append-only notes (naru task 1724), oldest first, with a small form
 * to add one. There is deliberately no edit or delete.
 */
function NotesSection({
  taskId,
  notes,
  onChanged,
}: {
  taskId: number
  notes: TaskNote[]
  onChanged: () => void
}) {
  const [draft, setDraft] = useState('')
  const [error, setError] = useState<string | null>(null)
  const [busy, setBusy] = useState(false)
  const body = noteToSubmit(draft)

  function add() {
    if (body === null) return
    setBusy(true)
    setError(null)
    addTaskNote(taskId, body).then(
      () => {
        setBusy(false)
        setDraft('')
        onChanged()
      },
      (e: unknown) => {
        setBusy(false)
        setError(e instanceof Error ? e.message : String(e))
      },
    )
  }

  return (
    <>
      <h2>Notes</h2>
      {notes.length === 0 && <p className="muted">no notes</p>}
      {notes.map((n) => {
        const session = sessionLabel(n.session)
        return (
          <div key={n.id} className="task-note">
            <p className="muted" title={formatTimestamp(n.created_at)}>
              {timeAgo(n.created_at)}
              {session !== null && <> · session {session}</>}
            </p>
            <p style={{ whiteSpace: 'pre-wrap' }}>{n.body}</p>
          </div>
        )
      })}
      <textarea
        value={draft}
        placeholder="add a note — notes are append-only"
        rows={2}
        onChange={(e) => setDraft(e.target.value)}
      />
      <p>
        <button onClick={add} disabled={body === null || busy}>
          add note
        </button>
        {error !== null && <span className="error"> {error}</span>}
      </p>
    </>
  )
}

/**
 * A task's frozen work receipt (task 920, spec D1–D6) — commits made during
 * the claim window, a diff summary, and a best-effort transcript link.
 * Renders nothing when `receipt` is `null`: most tasks have none (never
 * claimed, or the project has no `local_path`), and that is the ordinary
 * case, so the section must not shout about its absence.
 */
function ReceiptSection({
  taskId,
  receipt,
  onChanged,
}: {
  taskId: number
  receipt: TaskReceipt | null
  onChanged: () => void
}) {
  const [error, setError] = useState<string | null>(null)
  const [busy, setBusy] = useState(false)

  if (receipt === null) return null

  function regenerate() {
    setBusy(true)
    setError(null)
    regenerateTaskReceipt(taskId).then(
      () => {
        setBusy(false)
        onChanged()
      },
      (e: unknown) => {
        setBusy(false)
        setError(e instanceof Error ? e.message : String(e))
      },
    )
  }

  const label = transcriptLabel(receipt)

  return (
    <>
      <h2>Receipt</h2>
      <p className="muted">
        {/* A hand-corrected receipt must never silently pose as
            machine-generated (spec D6). */}
        {receipt.edited && <span className="badge">edited</span>}{' '}
        {receipt.branch !== null && <>branch {receipt.branch} · </>}
        {summarizeStat(receipt.stat)}
      </p>
      {receiptIsEmpty(receipt) ? (
        <p className="muted">No commits in the claim window.</p>
      ) : (
        <ul className="card-list">
          {receipt.commits.map((c) => (
            <ReceiptCommitRow key={c.hash} commit={c} />
          ))}
        </ul>
      )}
      {label !== null && <p className="muted">Transcript: {label}</p>}
      {receipt.acceptance !== undefined && (
        <>
          <p className="muted">
            Acceptance: {tickSummary(receipt.acceptance)}
          </p>
          <ul className="card-list">
            {receipt.acceptance.map((t) => {
              const badge = tickBadge(t)
              return (
                <li key={t.line}>
                  <span className={badge.className}>{badge.label}</span>{' '}
                  <span>
                    {t.line}. {t.text}
                  </span>
                  {t.proof !== null && (
                    <div className="muted git-file-label">{t.proof}</div>
                  )}
                </li>
              )
            })}
          </ul>
        </>
      )}
      <div className="description">
        <InlineEdit
          value={receipt.note ?? ''}
          multiline
          markdown
          placeholder="no note — click to add"
          onSave={(n) =>
            updateTaskReceipt(taskId, n === '' ? null : n).then(onChanged)
          }
        />
      </div>
      <p className="task-controls">
        <button type="button" onClick={regenerate} disabled={busy}>
          regenerate
        </button>
        <ConfirmDelete
          label="delete receipt"
          message="Deletes this task's receipt."
          onDelete={() => deleteTaskReceipt(taskId).then(onChanged)}
        />
        {error && <span className="error">{error}</span>}
      </p>
    </>
  )
}

/**
 * Task detail body, mounted inside `TaskModal`'s centered overlay. Mutations
 * call `onChanged` so the project view's list/board refetches alongside this
 * component's own refetch.
 */
export function TaskPanel({
  taskId,
  onClose,
  onChanged,
}: {
  taskId: number
  onClose: () => void
  onChanged: () => void
}) {
  const [selectError, setSelectError] = useState<string | null>(null)
  const { data, error, refetch } = useFetch(async () => {
    const task = await getTask(taskId)
    const [siblings, blockers, attachments, receipt, notes, projects] =
      await Promise.all([
        listTasks({ project: task.project_id }),
        listDependencies(taskId),
        listAttachments(taskId),
        getTaskReceipt(taskId),
        listTaskNotes(taskId),
        listProjects(true),
      ])
    // One level of nesting only (spec Assumption 6).
    const subtasks = siblings.filter((t) => t.parent_id === taskId)
    return { task, subtasks, blockers, attachments, receipt, notes, projects }
  }, `task-${taskId}`)

  const head = (
    <p className="panel-head">
      <button className="panel-close" onClick={onClose}>
        ✕
      </button>
    </p>
  )

  if (error)
    return (
      <>
        {head}
        <p className="error">{error}</p>
      </>
    )
  if (!data)
    return (
      <>
        {head}
        <p className="muted">Loading…</p>
      </>
    )

  const { task, subtasks, blockers, attachments, receipt, notes, projects } =
    data

  function changed() {
    refetch()
    onChanged()
  }

  // Status/priority save on change; errors land in the shared slot below.
  function patchSelect(patch: Parameters<typeof updateTask>[1]) {
    updateTask(taskId, patch).then(
      () => {
        setSelectError(null)
        changed()
      },
      (e: unknown) => {
        setSelectError(e instanceof Error ? e.message : String(e))
      },
    )
  }

  // Naru task 2729: the server moves the whole subtree and refuses a
  // subtask or anything in_progress; on success the task now lives under the
  // other project's route, so follow it there.
  function moveTo(projectId: number) {
    moveTask(taskId, projectId).then(
      () => {
        setSelectError(null)
        changed()
        window.location.hash = `#/projects/${projectId}/tasks/${taskId}`
      },
      (e: unknown) => {
        setSelectError(e instanceof Error ? e.message : String(e))
      },
    )
  }

  return (
    <>
      {head}
      {/* The name is derived from the description's first line and is not
          separately editable — editing the description below is the one write
          path for it (task 660). */}
      <h1>
        #{task.id} {task.name}
      </h1>
      <p className="task-controls">
        <select
          value={task.status}
          onChange={(e) => patchSelect({ status: e.target.value as Status })}
        >
          {STATUSES.map((s) => (
            <option key={s} value={s}>
              {statusLabel(s)}
            </option>
          ))}
        </select>{' '}
        <select
          value={task.priority}
          onChange={(e) =>
            patchSelect({ priority: e.target.value as Priority })
          }
        >
          {PRIORITIES.map((p) => (
            <option key={p} value={p}>
              {p}
            </option>
          ))}
        </select>{' '}
        <select
          aria-label="Project"
          value={task.project_id}
          disabled={task.parent_id !== null}
          title={
            task.parent_id !== null
              ? 'A subtask moves with its parent'
              : 'Move to another project (subtasks move too)'
          }
          onChange={(e) => moveTo(Number(e.target.value))}
        >
          {/* Archived projects are not offered as destinations (a task moved
              there would vanish from unscoped views); the current one stays
              listed so the controlled select keeps a matching option. */}
          {projects
            .filter((p) => !p.archived || p.id === task.project_id)
            .map((p) => (
              <option key={p.id} value={p.id}>
                {p.name}
              </option>
            ))}
        </select>
        {task.blocked && <span className="badge blocked"> blocked</span>}
        {selectError && <span className="error">{selectError}</span>}
      </p>
      {/* Claim (task 563 backend, surfaced here by 576). No status guard is
          needed: `Store::update_task` clears the claim whenever the status
          leaves `in_progress`, so a non-null `owner` *is* an in_progress hold.
          `claimed_at` is guarded separately only because the two columns are
          independently nullable in the generated type. */}
      {task.owner !== null && (
        <p className="claim-line">
          <span className="badge claim-badge">claimed</span> by{' '}
          <span className="claim-owner">{task.owner}</span>
          {task.claimed_at !== null && (
            <span className="muted" title={formatTimestamp(task.claimed_at)}>
              {' '}
              · {timeAgo(task.claimed_at)}
            </span>
          )}
        </p>
      )}
      <p className="tags-line">
        Tags:{' '}
        <InlineEdit
          value={task.tags.join(', ')}
          placeholder="none — click to add"
          onSave={(t) =>
            updateTask(taskId, { tags: parseTags(t) }).then(changed)
          }
        />
      </p>
      {task.parent_id !== null && (
        <p className="muted">
          Subtask of{' '}
          <a href={`#/projects/${task.project_id}/tasks/${task.parent_id}`}>
            task #{task.parent_id}
          </a>
        </p>
      )}
      {/* A div, not a p: these InlineEdits render markdown, and markdown emits
          block elements a <p> cannot legally contain (see InlineEdit). */}
      <div className="description">
        <InlineEdit
          value={task.description}
          multiline
          markdown
          placeholder="click to edit"
          onSave={(d) => updateTask(taskId, { description: d }).then(changed)}
        />
      </div>

      {/* The three long-text fields the CLI writes (`task update
          --acceptance/--artifact/--result`). Always shown, empty or not, so
          they read as click-to-fill slots rather than appearing only once an
          agent has populated them. */}
      <h2>Acceptance</h2>
      <div className="description">
        <InlineEdit
          value={task.acceptance ?? ''}
          multiline
          markdown
          placeholder="no acceptance criteria — click to add"
          onSave={(a) =>
            updateTask(taskId, { acceptance: a === '' ? null : a }).then(changed)
          }
        />
      </div>

      <h2>Artifact</h2>
      <p>
        <InlineEdit
          value={task.artifact ?? ''}
          placeholder="no artifact — click to add"
          onSave={(a) =>
            updateTask(taskId, { artifact: a === '' ? null : a }).then(changed)
          }
        />
      </p>

      <h2>Result</h2>
      <div className="description">
        <InlineEdit
          value={task.result ?? ''}
          multiline
          markdown
          placeholder="no result — click to add"
          onSave={(r) =>
            updateTask(taskId, { result: r === '' ? null : r }).then(changed)
          }
        />
      </div>

      <NotesSection taskId={taskId} notes={notes} onChanged={changed} />

      <ReceiptSection taskId={taskId} receipt={receipt} onChanged={changed} />

      <p>
        <ConfirmDelete
          label="delete task"
          message={`Deletes this task and ${subtasks.length} subtask(s).`}
          onDelete={() =>
            deleteTask(taskId).then(() => {
              onChanged()
              onClose()
            })
          }
        />
      </p>

      <h2>Subtasks</h2>
      <CreateSubtaskForm
        projectId={task.project_id}
        parentId={taskId}
        onCreated={changed}
      />
      {subtasks.length === 0 ? (
        <p className="muted">None.</p>
      ) : (
        <ul className="card-list">
          {subtasks.map((t) => (
            <TaskRow key={t.id} task={t} />
          ))}
        </ul>
      )}

      <h2>Blocked by</h2>
      {blockers.length === 0 ? (
        <p className="muted">Nothing.</p>
      ) : (
        <ul className="card-list">
          {blockers.map((b) => (
            <li key={b.id}>
              <a href={`#/projects/${b.project_id}/tasks/${b.id}`}>
                #{b.id} {b.name}
              </a>{' '}
              <span className={`badge status-${b.status}`}>{statusLabel(b.status)}</span>
            </li>
          ))}
        </ul>
      )}

      <h2>Attachments</h2>
      <AttachmentUploadForm taskId={taskId} onUploaded={changed} />
      {attachments.length === 0 ? (
        <p className="muted">None.</p>
      ) : (
        <ul className="card-list attachment-list">
          {attachments.map((a) => (
            <AttachmentRow key={a.id} attachment={a} onDeleted={changed} />
          ))}
        </ul>
      )}
    </>
  )
}
