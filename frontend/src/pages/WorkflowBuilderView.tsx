import { useEffect, useRef, useState } from 'react'
import {
  deleteWorkflow,
  duplicateWorkflow,
  exportWorkflow,
  getWorkflow,
  getWorkflowRun,
  listWorkflowLog,
  listWorkflowRuns,
  runWorkflow,
  updateWorkflow,
} from '../api'
import { ConfirmDelete } from '../components/ConfirmDelete'
import { WorkflowBuiltinUpdate } from '../components/WorkflowBuiltinUpdate'
import { WorkflowHistory } from '../components/WorkflowHistory'
import { InlineEdit } from '../components/InlineEdit'
import { useLiveContext } from '../liveContext'
import { formatTimestamp, timeAgo } from '../time'
import { useFetch } from '../useFetch'
import { WorkflowCanvas } from '../WorkflowCanvas'
import { PlayIcon } from '../components/WorkflowIcon'
import {
  BUILTIN_NOTE,
  BUILTIN_TITLE,
  builtinUpdateBadge,
  duplicateLabel,
  isBuiltin,
} from '../workflowBuiltin'
import { toggleLabel, workflowHref, workflowsListHref } from '../workflowOverview'
import { formatDuration, handledFailures, runPollMs, runSummary, runningRunId, stepClass } from '../workflowRun'
import type { WorkflowEdge } from '../types/WorkflowEdge'
import type { WorkflowRun } from '../types/WorkflowRun'

/** One finished run, step by step: status, timing and what each node produced
 *  or why it failed. */
function RunSteps({ run, edges }: { run: WorkflowRun; edges: WorkflowEdge[] }) {
  const handled = handledFailures(run, edges)
  return (
    <div className="workflow-run">
      <p className={run.status === 'failed' ? 'error' : 'muted'}>
        run #{run.id} · {run.trigger} · {runSummary(run)}
      </p>
      {run.input !== '' && (
        <p className="muted workflow-step-io">
          input: <code>{run.input}</code>
        </p>
      )}
      <ol className="workflow-steps">
        {run.steps.map((s) => (
          <li key={s.node_id} className={`workflow-step ${stepClass(s.status)}${handled.has(s.node_id) ? ' step-handled' : ''}`}>
            <div className="workflow-step-head">
              <span className="workflow-step-status">{handled.has(s.node_id) ? `${s.status} · handled` : s.status}</span>
              <b>{s.title}</b>
              <span className="muted">
                {s.kind} · {formatDuration(s.duration_ms)}
              </span>
            </div>
            {s.error && <pre className="workflow-step-out error">{s.error}</pre>}
            {s.output !== '' && <pre className="workflow-step-out">{s.output}</pre>}
          </li>
        ))}
      </ol>
    </div>
  )
}

function RecentRuns({
  workflowId,
  version,
  shownId,
  onShow,
}: {
  workflowId: number
  version: number
  shownId: number | null
  onShow: (run: WorkflowRun) => void
}) {
  const { data: runs, error } = useFetch(
    () => listWorkflowRuns(workflowId),
    `workflow-runs-${workflowId}-${version}`,
  )
  if (error) return <p className="error">{error}</p>
  if (!runs) return <p className="muted">Loading…</p>
  if (runs.length === 0) return <p className="muted">No runs yet.</p>
  return (
    <ul className="workflow-runs">
      {runs.map((r) => (
        <li key={r.id}>
          <button
            type="button"
            className={`workflow-runs-row${r.id === shownId ? ' active' : ''}`}
            onClick={() => onShow(r)}
          >
            <span className="muted">#{r.id}</span>
            <span className={r.status === 'failed' ? 'error' : ''}>{runSummary(r)}</span>
            <span className="muted" title={formatTimestamp(r.started_at)}>
              {r.trigger} · {timeAgo(r.started_at)}
            </span>
          </button>
        </li>
      ))}
    </ul>
  )
}

/** What `output` nodes with `target: log` have written; this workflow's
 *  lines unless "every workflow" is ticked, one named log or every log. */
function LogPanel({
  version,
  workflowId,
}: {
  version: number
  workflowId: number
}) {
  const [log, setLog] = useState('')
  const [everyWorkflow, setEveryWorkflow] = useState(false)
  const { data: lines, error } = useFetch(
    () =>
      listWorkflowLog(
        log.trim() || undefined,
        50,
        everyWorkflow ? undefined : workflowId,
      ),
    `workflow-log-${workflowId}-${everyWorkflow}-${log.trim()}-${version}`,
  )
  return (
    <div className="workflow-log">
      <input
        type="text"
        value={log}
        placeholder="log name (blank = every log)"
        onChange={(e) => setLog(e.target.value)}
      />
      <label className="muted">
        <input
          type="checkbox"
          checked={everyWorkflow}
          onChange={(e) => setEveryWorkflow(e.target.checked)}
        />{' '}
        every workflow
      </label>
      {error ? (
        <p className="error">{error}</p>
      ) : !lines ? (
        <p className="muted">Loading…</p>
      ) : lines.length === 0 ? (
        <p className="muted">Nothing logged.</p>
      ) : (
        <ul className="workflow-log-lines">
          {lines.map((l) => (
            <li key={l.id}>
              <span className="muted" title={formatTimestamp(l.created_at)}>
                {l.log}
              </span>
              <span>{l.text}</span>
            </li>
          ))}
        </ul>
      )}
    </div>
  )
}

/**
 * One workflow rendered in place inside ProjectTasksPage's frame: a one-row
 * header (name, description, Run, and a ⋯ menu for the rest), then a tab row
 * switching between the builder canvas and the run views (the shown run's
 * steps, recent runs, and the logs). The canvas owns node/edge
 * editing; this owns the workflow-level fields and running it.
 */
export function WorkflowBuilderView({
  projectId,
  workflowId,
  onDeleted,
  onBack,
}: {
  /** null = a global workflow (no project). */
  projectId: number | null
  workflowId: number
  /** Called after a delete instead of leaving for the list route (the dock panel has no route to leave). */
  onDeleted?: () => void
  /** Called by "← workflows" instead of following its link (a dock workflow tab, naru task 3091). */
  onBack?: () => void
}) {
  const { data: view, error, refetch } = useFetch(
    () => getWorkflow(workflowId),
    `workflow-${workflowId}`,
  )
  const [input, setInput] = useState('')
  const [running, setRunning] = useState(false)
  const [runError, setRunError] = useState<string | null>(null)
  const [shown, setShown] = useState<WorkflowRun | null>(null)
  const [tab, setTab] = useState<'canvas' | 'steps' | 'runs' | 'log'>('canvas')
  // Graph editor or the version history (naru task 2053), in place.
  const [historyOpen, setHistoryOpen] = useState(false)
  const [updateOpen, setUpdateOpen] = useState(false)
  const [updateNote, setUpdateNote] = useState<string | null>(null)
  const titleRef = useRef<HTMLHeadingElement>(null)
  // The ⋯ menu holding the less-used actions (naru task 2421).
  const [menuOpen, setMenuOpen] = useState(false)
  const menuRef = useRef<HTMLDivElement>(null)
  // Bumped on every run so the recent-runs and log lists refetch.
  const [runVersion, setRunVersion] = useState(0)
  useEffect(() => {
    if (!menuOpen) return
    const onDown = (e: MouseEvent) => {
      if (menuRef.current && !menuRef.current.contains(e.target as Node)) setMenuOpen(false)
    }
    const onKey = (e: KeyboardEvent) => {
      if (e.key === 'Escape') setMenuOpen(false)
    }
    document.addEventListener('mousedown', onDown)
    document.addEventListener('keydown', onKey)
    return () => {
      document.removeEventListener('mousedown', onDown)
      document.removeEventListener('keydown', onKey)
    }
  }, [menuOpen])
  // Live run view (mesa task 1631): the run list is polled — fast while a run
  // is in progress here or anywhere (CLI, watcher, voice), slow otherwise —
  // and the running run is polled whole so its steps repaint the canvas.
  const [liveSeen, setLiveSeen] = useState<number | null>(null)
  const { data: recentRuns } = useFetch(
    () => listWorkflowRuns(workflowId),
    `workflow-live-runs-${workflowId}`,
    { pollMs: runPollMs(running, liveSeen) },
  )
  const liveId = runningRunId(recentRuns)
  const { data: liveRun } = useFetch(
    () => (liveId === null ? Promise.resolve(null) : getWorkflowRun(liveId)),
    `workflow-live-run-${liveId ?? 'none'}`,
    { pollMs: liveId === null ? undefined : 1000 },
  )
  if (liveId !== null && liveSeen !== liveId) setLiveSeen(liveId)
  // A followed run that is no longer running has ended: show its final
  // record and refresh the recent-runs and log lists.
  useEffect(() => {
    if (!recentRuns || liveId !== null || liveSeen === null) return
    getWorkflowRun(liveSeen).then(
      (done) => {
        setLiveSeen(null)
        setShown(done)
        setRunVersion((v) => v + 1)
      },
      () => setLiveSeen(null),
    )
  }, [recentRuns, liveId, liveSeen])
  // What the person is looking at (mesa task 888) — reported ahead of the
  // early returns below, per the rules of hooks, so a workflow still loading
  // says which one it is. The name is the sayable handle; the id the identity.
  useLiveContext({
    kind: 'workflows',
    id: String(workflowId),
    label: view?.workflow.name ?? null,
    detail: null,
  })

  function run() {
    setRunning(true)
    setRunError(null)
    runWorkflow(workflowId, input).then(
      (done) => {
        setRunning(false)
        setShown(done)
        setRunVersion((v) => v + 1)
      },
      (err: unknown) => {
        setRunning(false)
        setRunError(err instanceof Error ? err.message : String(err))
      },
    )
  }

  if (error) return <p className="error">{error}</p>
  if (!view) return <p className="muted">Loading…</p>

  const wf = view.workflow
  const builtin = isBuiltin(wf)
  const updateBadge = builtinUpdateBadge(wf)
  const live = liveId !== null && liveRun?.id === liveId ? liveRun : null
  // Until the final record lands, keep the last live one on screen rather
  // than flashing the previous run.
  const lastLive = liveSeen !== null && liveRun?.id === liveSeen ? liveRun : null
  const display = live ?? lastLive ?? shown

  return (
    <div className="workflow-page">
      <div className="workflow-head">
        <a
          className="workflow-back"
          href={workflowsListHref(projectId)}
          title="Back to workflows"
          onClick={
            onBack
              ? (e) => {
                  if (e.metaKey || e.ctrlKey || e.shiftKey || e.altKey) return
                  e.preventDefault()
                  onBack()
                }
              : undefined
          }
        >
          ←
        </a>
        <h2 className="workflow-title" ref={titleRef} tabIndex={-1}>
          {builtin ? (
            wf.name
          ) : (
            <InlineEdit
              value={wf.name}
              onSave={(name) => updateWorkflow(workflowId, { name }).then(() => refetch())}
            />
          )}
          {builtin && (
            <>
              {' '}
              <span className="library-badge" title={BUILTIN_TITLE}>
                built-in
              </span>
            </>
          )}
          {updateBadge && (
            <>
              {' '}
              <button
                type="button"
                className="library-badge"
                title={updateBadge.title}
                aria-label={updateBadge.label}
                aria-expanded={updateOpen}
                onClick={() => setUpdateOpen((o) => !o)}
              >
                {updateBadge.text}
              </button>
            </>
          )}
          <span className="muted workflow-title-tag"> · workflow{wf.enabled ? '' : ' · disabled'}</span>
        </h2>
        <div className="muted workflow-desc" title={wf.description ?? undefined}>
          {builtin ? (
            wf.description
          ) : (
            <InlineEdit
              value={wf.description ?? ''}
              multiline
              placeholder="no description — click to add"
              onSave={(d) =>
                updateWorkflow(workflowId, { description: d === '' ? null : d }).then(() => refetch())
              }
            />
          )}
        </div>
        <div className="workflow-head-actions">
          <input
            type="text"
            className="workflow-run-input"
            value={input}
            placeholder="run input (optional)"
            onChange={(e) => setInput(e.target.value)}
          />
          <button type="button" className="workflow-run-btn" disabled={running || liveId !== null} onClick={run}>
            {running || liveId !== null ? 'running…' : (
              <>
                <PlayIcon /> Run
              </>
            )}
          </button>
          <div className="workflow-menu" ref={menuRef}>
            <button
              type="button"
              aria-label="More workflow actions"
              title="More actions"
              aria-haspopup="menu"
              aria-expanded={menuOpen}
              onClick={() => setMenuOpen((o) => !o)}
            >
              ⋯
            </button>
            {menuOpen && (
              <div className="workflow-menu-list" role="menu">
                <button
                  type="button"
                  role="menuitem"
                  title={wf.enabled ? 'Enabled: fires from its trigger' : 'Disabled: only runs when asked'}
                  onClick={() => {
                    setMenuOpen(false)
                    updateWorkflow(workflowId, { enabled: !wf.enabled }).then(
                      () => refetch(),
                      (err: unknown) => setRunError(err instanceof Error ? err.message : String(err)),
                    )
                  }}
                >
                  {toggleLabel(wf)}
                </button>
                <button
                  type="button"
                  role="menuitem"
                  aria-label="Workflow history"
                  className={historyOpen ? 'selected' : undefined}
                  onClick={() => {
                    setMenuOpen(false)
                    setHistoryOpen((o) => !o)
                  }}
                >
                  History
                </button>
                <button
                  type="button"
                  role="menuitem"
                  onClick={() => {
                    setMenuOpen(false)
                    duplicateWorkflow(workflowId).then(
                      (v) => {
                        window.location.hash = workflowHref(v.workflow)
                      },
                      (err: unknown) => setRunError(err instanceof Error ? err.message : String(err)),
                    )
                  }}
                >
                  {duplicateLabel(wf)}
                </button>
                <button
                  type="button"
                  role="menuitem"
                  onClick={() => {
                    setMenuOpen(false)
                    exportWorkflow(workflowId).then(
                      ({ filename, text }) => {
                        const url = URL.createObjectURL(new Blob([text], { type: 'application/json' }))
                        const a = document.createElement('a')
                        a.href = url
                        a.download = filename
                        a.click()
                        URL.revokeObjectURL(url)
                      },
                      (err: unknown) => setRunError(err instanceof Error ? err.message : String(err)),
                    )
                  }}
                >
                  export
                </button>
                {!builtin && (
                <ConfirmDelete
                  label="delete workflow"
                  message={`Deletes this workflow with its ${view.nodes.length} node(s), ${view.edges.length} edge(s) and its run history. Entries it wrote to logs are kept.`}
                  onDelete={() =>
                    deleteWorkflow(workflowId).then(() => {
                      if (onDeleted) return onDeleted()
                      window.location.hash = workflowsListHref(projectId)
                    })
                  }
                />
                )}
              </div>
            )}
          </div>
        </div>
      </div>
      {builtin && <p className="muted">{BUILTIN_NOTE}</p>}
      {updateNote !== null && !updateBadge && <p className="muted">{updateNote}</p>}
      {updateBadge && updateOpen && (
        <WorkflowBuiltinUpdate
          workflowId={workflowId}
          onClose={() => {
            setUpdateOpen(false)
            titleRef.current?.focus()
          }}
          onDone={(note) => {
            setUpdateOpen(false)
            setUpdateNote(note)
            refetch()
            titleRef.current?.focus()
          }}
        />
      )}
      {runError && <p className="error">could not run: {runError}</p>}

      {historyOpen ? (
        <div className="workflow-view">
          <p>
            <button type="button" onClick={() => setHistoryOpen(false)}>
              ← graph
            </button>
          </p>
          <WorkflowHistory workflowId={workflowId} onRestored={refetch} readOnly={builtin} />
        </div>
      ) : (
        <>
          <div className="tabs workflow-runtabs">
            {(['canvas', 'steps', 'runs', 'log'] as const).map((t) => (
              <button
                key={t}
                type="button"
                className={tab === t ? 'active' : ''}
                onClick={() => setTab(t)}
              >
                {t === 'canvas' ? 'Canvas' : t === 'steps' ? 'Last run' : t === 'runs' ? 'Recent runs' : 'Log'}
                {t === 'steps' && display && (
                  <span className={`workflow-runtab-badge run-${display.status}`}>{display.status}</span>
                )}
              </button>
            ))}
          </div>
          {/* Hidden, not unmounted, on the run tabs: the canvas keeps its
              selection and an unsaved inspector edit across a look at a run.
              Keyed by workflow id: a switch remounts the canvas so React Flow
              re-reads that workflow's saved viewport (defaultViewport is
              mount-time). */}
          <div className="workflow-canvas-slot" hidden={tab !== 'canvas'}>
            <WorkflowCanvas
              key={workflowId}
              view={view}
              run={display}
              onChanged={refetch}
              readOnly={builtin}
            />
          </div>
          {tab === 'steps' && (
            <div className="workflow-view">
              {display ? <RunSteps run={display} edges={view.edges} /> : <p className="muted">Run it to see each step here.</p>}
            </div>
          )}
          {tab === 'runs' && (
            <div className="workflow-view">
              <RecentRuns
                workflowId={workflowId}
                version={runVersion}
                shownId={shown?.id ?? null}
                onShow={(r) => {
                  setShown(r)
                  setTab('steps')
                }}
              />
            </div>
          )}
          {tab === 'log' && (
            <div className="workflow-view">
              <LogPanel version={runVersion} workflowId={workflowId} />
            </div>
          )}
        </>
      )}
    </div>
  )
}
