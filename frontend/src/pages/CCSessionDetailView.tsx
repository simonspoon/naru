import { useState } from 'react'
import {
  getCcSessionDetail,
  getLiveSessionBoardHistory,
  listProjects,
  liveTurnInkUrl,
  putCcAssignment,
} from '../api'
import { AUTO, assignableProjects, assignmentValue, parseAssignmentValue } from '../ccAssign'
import { ccBackLink, ccTimelineHref, type CcOrigin } from '../ccOrigin'
import { Donut, Sparkbars } from '../components/charts'
import { DataTable, Kpi } from '../components/ccTable'
import { BoardBody } from '../components/LiveBoardPanel'
import { boardTitle, clampBoardIndex, stepBoard } from '../liveBoard'
import { shortModel } from '../sessionGraph'
import {
  TIMELINE,
  type TimelineRect,
  type TimelineSpan,
  bucketSeries,
  cacheHitRatio,
  fmtDuration,
  fmtInt,
  fmtPct,
  fmtTok,
  fmtUsd,
  largestWaitingGap,
  modelColor,
  timelineBar,
  timelineGridBottom,
  timelineHeight,
  timelineHint,
  timelineLegend,
  timelineNotePlacement,
  timelineRowY,
  timelineSegments,
  timelineSpanOf,
  timelineThreads,
  timelineTicks,
  tokenSlices,
  tokensPerMinute,
  topTools,
  waitingLabelPlacement,
} from '../sessionDetail'
import type { CcSessionDetail } from '../types/CcSessionDetail'
import type { CcSessionThreadStat } from '../types/CcSessionThreadStat'
import type { LiveBoardHistoryEntry } from '../types/LiveBoardHistoryEntry'
import type { Project } from '../types/Project'
import { useLiveContext } from '../liveContext'
import { useFetch } from '../useFetch'

// One session's detail page (`#/cc/sessions/:id`) — the DEFAULT drill-down from
// the Sessions table. KPIs, a token-composition donut, an activity series over
// the span, and per-tool / per-model / per-subagent breakdowns; the call tree
// itself is one link away at `#/cc/sessions/:id/graph`.
//
// Every number here comes from `GET /api/cc/sessions/{id}`, which aggregates
// every persisted row server-side. None of it is derived from the graph
// payload: that one caps its tool nodes and its tool/response nodes repeat one
// message's usage, so a per-tool count taken from it would silently cover a
// prefix and a token-over-time series is not recoverable at all.
//
// `agent`, `skill`, `description`, tool names and `project`/`cwd` are untrusted
// transcript text — every one of them is rendered as a text child or a `title`,
// never as markup, a URL or an `href`.

const TOP_TOOLS = 12

const stamp = (iso: string | null) => (iso ? iso.replace('T', ' ').slice(0, 16) : '—')
const clock = (iso: string | null) => (iso ? iso.replace('T', ' ').slice(11, 16) : '')

export function CCSessionDetailView({
  sessionId,
  origin,
}: {
  sessionId: string
  origin: CcOrigin
}) {
  const { data, error, refetch } = useFetch(
    () => getCcSessionDetail(sessionId),
    `cc-detail:${sessionId}`,
  )
  const { data: projects } = useFetch(() => listProjects(), 'cc-detail-projects')
  // What the person is looking at (mesa task 888). The whole session id is the
  // identity; the label is what the heading says out loud — the project it ran
  // in, once that has landed, and the short id nobody would read a UUID for.
  useLiveContext({
    kind: 'dashboard',
    id: sessionId,
    label: data?.project
      ? `${data.project} session ${sessionId.split('-')[0]}`
      : `session ${sessionId.split('-')[0]}`,
    detail: null,
  })

  const back = ccBackLink(origin, data?.project ?? null)

  return (
    <div className="cc-dashboard-page">
      <header className="cc-graph-head">
        {/* Back out to wherever this session was drilled into from (mesa task
            1234): the project dashboard whose Sessions table linked here, or
            the global one. The origin is in the route, so a reload keeps it. */}
        <a className="cc-graph-back" href={back.href}>
          {back.label}
        </a>
        <h1>Session {sessionId.split('-')[0]}</h1>
        {data && (
          <div className="cc-graph-meta">
            {data.project && <span className="cc-badge">{data.project}</span>}
            {data.git_branch && <span className="cc-graph-branch">{data.git_branch}</span>}
            <span>
              {stamp(data.start)} → {clock(data.end) || '—'}
            </span>
          </div>
        )}
        <a className="cc-graph-back cc-detail-graphlink" href={ccTimelineHref(sessionId, origin)}>
          Timeline →
        </a>
      </header>

      {error && <p className="error">{error}</p>}
      {!data && !error && <p className="muted">Loading…</p>}
      {data && <Body d={data} origin={origin} projects={projects ?? []} onChanged={refetch} />}
    </div>
  )
}

function Body({
  d,
  origin,
  projects,
  onChanged,
}: {
  d: CcSessionDetail
  origin: CcOrigin
  projects: Project[]
  onChanged: () => Promise<void>
}) {
  const slices = tokenSlices(d.tokens)
  const perMin = tokensPerMinute(d.total_tokens, d.duration_minutes)
  const tools = topTools(d.tools, TOP_TOOLS)
  const maxCalls = Math.max(1, ...tools.map((t) => t.calls))
  const threads: CcSessionThreadStat[] = [d.main, ...d.agents]

  return (
    <>
      <div className="cc-kpis">
        <Kpi
          label="Tokens"
          value={fmtTok(d.total_tokens)}
          sub={`${fmtTok(d.tokens.input)} in · ${fmtTok(d.tokens.output)} out`}
        />
        <Kpi label="Est. cost" value={fmtUsd(d.est_cost_usd)} sub="estimated" />
        <Kpi label="Duration" value={fmtDuration(d.duration_minutes)} sub={stamp(d.start)} />
        <Kpi label="Messages" value={fmtInt(d.messages)} />
        <Kpi
          label="Tool calls"
          value={fmtInt(d.tool_calls)}
          sub={`${d.tools.length} distinct tools`}
        />
        <Kpi
          label="Subagents"
          value={fmtInt(d.agent_runs)}
          sub={d.agent_runs > 0 ? `${fmtTok(subagentTokens(d))} tok` : 'none'}
        />
        <Kpi
          label="Cache hit"
          value={fmtPct(cacheHitRatio(d.tokens))}
          sub={`${fmtTok(d.tokens.cache_read)} cached`}
        />
        <Kpi label="Tokens/min" value={fmtTok(Math.round(perMin))} sub="over the span" />
      </div>

      <div className="cc-grid">
        <section className="cc-panel">
          <h2>Token composition</h2>
          {slices.length === 0 ? (
            <p className="muted">This session recorded no token usage.</p>
          ) : (
            <div className="cc-donut-wrap">
              <Donut slices={slices} />
              <ul className="cc-legend-list">
                {slices.map((s) => (
                  <li key={s.label}>
                    <span className="swatch" style={{ background: s.color }} />
                    <span className="cc-legend-name">{s.label}</span>
                    <span className="num">{fmtTok(s.value)}</span>
                  </li>
                ))}
              </ul>
            </div>
          )}
        </section>

        <section className="cc-panel">
          <h2>Activity</h2>
          <p className="muted cc-hint">
            {d.activity.length === 1
              ? 'The session has no measurable span — one bucket holds everything.'
              : `${d.activity.length} equal buckets across the session.`}
          </p>
          {/* Two series rather than one stacked chart: tokens and tool calls
              differ by three orders of magnitude, so sharing a scale would
              flatten the calls into the axis. */}
          <div className="cc-spark-row">
            <span className="cc-spark-label">tokens</span>
            <Sparkbars values={bucketSeries(d.activity, 'total_tokens')} color="var(--cyan)" />
          </div>
          <div className="cc-spark-row">
            <span className="cc-spark-label">tool calls</span>
            <Sparkbars values={bucketSeries(d.activity, 'tool_calls')} color="var(--magenta)" />
          </div>
          <div className="cc-axis">
            <span>{stamp(d.start)}</span>
            <span>{stamp(d.end)}</span>
          </div>
        </section>
      </div>

      <TimelineByAgent d={d} />

      {d.live_session_id !== null && <Whiteboards liveSessionId={d.live_session_id} />}

      <section className="cc-panel">
        <h2>Top tools</h2>
        {tools.length === 0 ? (
          <p className="muted">This session made no tool calls.</p>
        ) : (
          <ul className="cc-toolbars">
            {tools.map((t) => (
              <li key={t.name}>
                {/* Untrusted transcript text: a text child, and the title is
                    plain text too. */}
                <span className="cc-toolbar-name" title={t.name}>
                  {t.name}
                </span>
                <span className="cc-toolbar-track">
                  <span
                    className="cc-toolbar-fill"
                    style={{ width: `${(t.calls / maxCalls) * 100}%` }}
                  />
                </span>
                <span className="cc-toolbar-num">{fmtInt(t.calls)}</span>
                <span className="cc-toolbar-sub muted">
                  {t.subagent_calls > 0 ? `${fmtInt(t.subagent_calls)} by subagents` : ''}
                </span>
              </li>
            ))}
          </ul>
        )}
      </section>

      {d.skills.length > 0 && (
        <section className="cc-panel">
          <h2>Skills</h2>
          <DataTable
            rows={d.skills}
            rowKey={(s) => s.name}
            initialKey="calls"
            empty="No skill invocations in this session."
            cols={[
              { key: 'name', label: 'Skill', render: (s) => s.name, sort: (s) => s.name },
              {
                key: 'calls',
                label: 'Calls',
                numeric: true,
                render: (s) => fmtInt(s.calls),
                sort: (s) => s.calls,
              },
            ]}
          />
        </section>
      )}

      <section className="cc-panel">
        <h2>Models</h2>
        <DataTable
          rows={d.models}
          rowKey={(m) => m.model}
          initialKey="tokens"
          empty="This session recorded no model usage."
          cols={[
            {
              key: 'model',
              label: 'Model',
              render: (m) => <span title={m.model}>{shortModel(m.model) ?? m.model}</span>,
              sort: (m) => m.model,
            },
            {
              key: 'messages',
              label: 'Msgs',
              numeric: true,
              render: (m) => fmtInt(m.messages),
              sort: (m) => m.messages,
            },
            {
              key: 'tokens',
              label: 'Tokens',
              numeric: true,
              render: (m) => fmtTok(m.total_tokens),
              sort: (m) => m.total_tokens,
            },
            {
              key: 'cost',
              label: 'Est. cost',
              numeric: true,
              render: (m) => fmtUsd(m.est_cost_usd),
              sort: (m) => m.est_cost_usd,
            },
          ]}
        />
      </section>

      <section className="cc-panel">
        <h2>Threads</h2>
        <p className="muted cc-hint">
          {d.agents.length === 0
            ? 'This session ran no subagents — everything below is the main thread.'
            : 'The main thread and each subagent, so their spend is directly comparable.'}
        </p>
        <DataTable
          rows={threads}
          rowKey={(t) => t.agent_id ?? 'main'}
          initialKey="tokens"
          empty="No threads recorded."
          cols={[
            {
              key: 'thread',
              label: 'Thread',
              render: (t) =>
                t.agent_id == null ? (
                  <strong>main</strong>
                ) : (
                  <span title={t.agent_id}>{t.agent ?? 'subagent'}</span>
                ),
              sort: (t) => (t.agent_id == null ? '' : (t.agent ?? t.agent_id)),
            },
            { key: 'skill', label: 'Skill', render: (t) => t.skill ?? '—' },
            {
              key: 'description',
              label: 'Description',
              render: (t) => <span title={t.description ?? undefined}>{t.description ?? '—'}</span>,
            },
            {
              key: 'project',
              label: 'Project',
              render: (t) =>
                t.agent_id == null ? (
                  '—'
                ) : (
                  <ProjectSelect
                    sessionId={d.session_id}
                    agentId={t.agent_id}
                    value={t.assigned_project_id}
                    projects={projects}
                    onChanged={onChanged}
                  />
                ),
            },
            {
              key: 'depth',
              label: 'Depth',
              numeric: true,
              render: (t) => (t.spawn_depth == null ? '—' : String(t.spawn_depth)),
              sort: (t) => t.spawn_depth ?? 0,
            },
            {
              key: 'model',
              label: 'Model',
              render: (t) => (t.model ? (shortModel(t.model) ?? t.model) : '—'),
            },
            {
              key: 'messages',
              label: 'Msgs',
              numeric: true,
              render: (t) => fmtInt(t.messages),
              sort: (t) => t.messages,
            },
            {
              key: 'tools',
              label: 'Tools',
              numeric: true,
              render: (t) => fmtInt(t.tool_calls),
              sort: (t) => t.tool_calls,
            },
            {
              key: 'tokens',
              label: 'Tokens',
              numeric: true,
              render: (t) => fmtTok(t.total_tokens),
              sort: (t) => t.total_tokens,
            },
            {
              key: 'cost',
              label: 'Est. cost',
              numeric: true,
              render: (t) => fmtUsd(t.est_cost_usd),
              sort: (t) => t.est_cost_usd,
            },
          ]}
        />
      </section>

      <section className="cc-panel">
        <h2>Details</h2>
        <dl className="cc-details">
          <dt>Session id</dt>
          <dd>{d.session_id}</dd>
          <dt>Working dir</dt>
          <dd>{d.cwd ?? '—'}</dd>
          <dt>Project</dt>
          <dd>
            <ProjectSelect
              sessionId={d.session_id}
              agentId={null}
              value={d.assigned_project_id}
              projects={projects}
              onChanged={onChanged}
            />
          </dd>
          <dt>Branch</dt>
          <dd>{d.git_branch ?? '—'}</dd>
          <dt>Entrypoint</dt>
          <dd>{d.entrypoint ?? '—'}</dd>
          <dt>Start</dt>
          <dd>{stamp(d.start)}</dd>
          <dt>End</dt>
          <dd>{stamp(d.end)}</dd>
        </dl>
        <p className="muted cc-hint">
          Costs are estimates from a static price table. <a href={ccTimelineHref(d.session_id, origin)}>
            Open the timeline →
          </a>
        </p>
      </section>
    </>
  )
}

// The manual project override for the whole session (`agentId` null) or one
// subagent run — `PUT /api/cc/assignments`. "auto" removes it, leaving the
// session attributed by cwd. Project names are person-authored but still go in
// as text children.
function ProjectSelect({
  sessionId,
  agentId,
  value,
  projects,
  onChanged,
}: {
  sessionId: string
  agentId: string | null
  value: number | null
  projects: Project[]
  onChanged: () => Promise<void>
}) {
  const [busy, setBusy] = useState(false)
  const [err, setErr] = useState<string | null>(null)
  const change = async (v: string) => {
    setBusy(true)
    setErr(null)
    try {
      await putCcAssignment(sessionId, agentId, parseAssignmentValue(v))
      await onChanged()
    } catch (e) {
      setErr(e instanceof Error ? e.message : String(e))
    } finally {
      setBusy(false)
    }
  }
  return (
    <>
      <select
        className="cc-assign-select"
        aria-label={agentId == null ? 'Project for this session' : 'Project for this subagent run'}
        value={assignmentValue(value)}
        disabled={busy}
        onChange={(e) => void change(e.target.value)}
      >
        <option value={AUTO}>auto (cwd)</option>
        {assignableProjects(projects, value).map((p) => (
          <option key={p.id} value={String(p.id)}>
            {p.name}
          </option>
        ))}
      </select>
      {err && <span className="error">{err}</span>}
    </>
  )
}

function subagentTokens(d: CcSessionDetail): number {
  return d.agents.reduce((s, a) => s + a.total_tokens, 0)
}

// The Gantt card: one row per thread on a shared axis, main first. Every
// coordinate comes from `sessionDetail.ts` — this function only draws.
//
// The main row's two textures are the point of the card: the hatch is the
// thread's whole span drawn as background, and its active stretches are painted
// over it, so the gaps where it was waiting on a subagent show through.
function TimelineByAgent({ d }: { d: CcSessionDetail }) {
  const threads = timelineThreads(d)
  const span = timelineSpanOf(threads)
  const gridBottom = timelineGridBottom(threads.length)
  const legend = timelineLegend(threads)
  // Only when a gap is actually left un-painted: a session with no subagents
  // draws one unbroken main bar, and a swatch for a texture nothing wears
  // reads as a missing feature.
  const hatched = span != null && largestWaitingGap(threads[0], span) != null

  return (
    <section className="cc-panel">
      <h2>Timeline by agent</h2>
      <p className="muted cc-hint">{timelineHint(threads, d.duration_minutes)}</p>
      {span == null ? (
        <p className="muted">No thread in this session carries a timestamp.</p>
      ) : (
        <>
          <svg
            className="cc-timeline"
            viewBox={`0 0 ${TIMELINE.width} ${timelineHeight(threads.length)}`}
            role="img"
            aria-label="Timeline by agent"
          >
            <defs>
              <pattern
                id="cc-timeline-hatch"
                width="6"
                height="6"
                patternUnits="userSpaceOnUse"
                patternTransform="rotate(45)"
              >
                <line x1="0" y1="0" x2="0" y2="6" stroke="var(--border-bright)" strokeWidth="1.5" />
              </pattern>
            </defs>
            {timelineTicks(span).map((t) => (
              <g key={t.ms}>
                <line
                  x1={t.x}
                  y1={TIMELINE.gridTop}
                  x2={t.x}
                  y2={gridBottom}
                  stroke="var(--border)"
                />
                <text x={t.x} y={gridBottom + 18} textAnchor="middle" className="cc-timeline-sub">
                  {t.label}
                </text>
              </g>
            ))}
            {threads.map((t, i) => (
              <TimelineRow key={t.agent_id ?? 'main'} t={t} i={i} span={span} />
            ))}
          </svg>
          <div className="cc-timeline-legend">
            {legend.map((l) => (
              <span key={l.label}>
                <i className="swatch" style={{ background: l.color }} />
                {l.label}
              </span>
            ))}
            {hatched && (
              <span>
                <i className="swatch cc-timeline-swatch-wait" />
                waiting
              </span>
            )}
          </div>
        </>
      )}
    </section>
  )
}

/**
 * The whiteboards a `naru live` conversation this session drove pushed
 * (mesa task 1448, `docs/live.md` "Looking up a past session's
 * whiteboards") — browsed exactly as the live panel browses a running
 * conversation's, through the same `BoardBody`, since the render route
 * answers identically whether the session is live or has ended. Only
 * rendered by the caller when `live_session_id` names one at all.
 */
function Whiteboards({ liveSessionId }: { liveSessionId: number }) {
  const { data, error } = useFetch(
    () => getLiveSessionBoardHistory(liveSessionId),
    `cc-live-boards:${liveSessionId}`,
  )
  const [index, setIndex] = useState<number | null>(null)

  return (
    <section className="cc-panel">
      <h2>Whiteboards</h2>
      {error && <p className="error">{error}</p>}
      {!data && !error && <p className="muted">Loading…</p>}
      {data && data.length === 0 && (
        <p className="muted">
          Live session #{liveSessionId} pushed no whiteboards.
        </p>
      )}
      {data && data.length > 0 && (
        <WhiteboardHistory liveSessionId={liveSessionId} boards={data} index={index} onStep={setIndex} />
      )}
    </section>
  )
}

function WhiteboardHistory({
  liveSessionId,
  boards,
  index,
  onStep,
}: {
  liveSessionId: number
  boards: LiveBoardHistoryEntry[]
  index: number | null
  onStep: (index: number) => void
}) {
  const at = clampBoardIndex(index, boards.length) ?? boards.length - 1
  const board = boards[at]

  return (
    <>
      <div className="cc-hint">
        <p className="muted">
          Live session #{liveSessionId} — {boards.length === 1 ? '1 whiteboard' : `${boards.length} whiteboards`}
        </p>
        <div className="cc-board-nav">
          <button
            type="button"
            disabled={stepBoard(at, -1, boards.length) === at}
            onClick={() => onStep(stepBoard(at, -1, boards.length) ?? at)}
          >
            ← Older
          </button>
          <span className="muted">
            {at + 1} of {boards.length} — {boardTitle(board)} — {board.created_at.replace('T', ' ').slice(0, 16)}
          </span>
          <button
            type="button"
            disabled={stepBoard(at, 1, boards.length) === at}
            onClick={() => onStep(stepBoard(at, 1, boards.length) ?? at)}
          >
            Newer →
          </button>
        </div>
      </div>
      <div className="live-board-stage cc-board-stage">
        <BoardBody board={board} />
      </div>
      {board.ink.length > 0 && (
        <div className="cc-board-ink">
          <p className="muted cc-hint">
            The person's ink on this board, in order:
          </p>
          <div className="cc-board-ink-row">
            {board.ink.map((ink) =>
              ink.available ? (
                <img
                  key={ink.turn_id}
                  className="cc-board-ink-thumb"
                  src={liveTurnInkUrl(ink.turn_id)}
                  alt={`ink from turn ${ink.turn_id}`}
                />
              ) : (
                <span key={ink.turn_id} className="muted cc-board-ink-gone">
                  ink from {ink.created_at.replace('T', ' ').slice(0, 16)} is no longer kept
                  (older than 30 days)
                </span>
              ),
            )}
          </div>
        </div>
      )}
    </>
  )
}

function TimelineRow({
  t,
  i,
  span,
}: {
  t: CcSessionThreadStat
  i: number
  span: TimelineSpan
}) {
  const y = timelineRowY(i)
  const isMain = t.agent_id == null
  const bar = timelineBar(t, span)
  const color = modelColor(t.model)
  // Untrusted transcript text, both of them: text children, never markup.
  const name = isMain ? 'main' : (t.agent ?? 'subagent')
  const tip = `${fmtTok(t.total_tokens)} tokens · ${fmtInt(t.tool_calls)} tool calls · ${fmtUsd(
    t.est_cost_usd,
  )}`

  return (
    <g>
      <text x={TIMELINE.labelRight} y={y + 11} textAnchor="end" className="cc-timeline-name">
        {name}
      </text>
      <text x={TIMELINE.labelRight} y={y + 25} textAnchor="end" className="cc-timeline-sub">
        {`${shortModel(t.model) ?? 'no model'}, ${fmtUsd(t.est_cost_usd)}`}
      </text>
      {bar == null ? (
        /* No start or no end: the row is still listed, with an em-dash where
           the bar would be. */
        <text x={TIMELINE.x0} y={y + 16} className="cc-timeline-sub">
          —
        </text>
      ) : isMain ? (
        <>
          <rect
            x={bar.x}
            y={y}
            width={bar.w}
            height={TIMELINE.barH}
            rx={4}
            fill="url(#cc-timeline-hatch)"
          >
            <title>{tip}</title>
          </rect>
          {timelineSegments(t, span).map((s, k) => (
            <rect
              /* Index: two instants clamped to the same right edge would
                 otherwise share a key. The list is derived and never reorders. */
              key={k}
              x={s.x}
              y={y}
              width={s.w}
              height={TIMELINE.barH}
              rx={3}
              fill={color}
            >
              <title>{tip}</title>
            </rect>
          ))}
          <WaitingLabel t={t} span={span} y={y} />
        </>
      ) : (
        <>
          <rect x={bar.x} y={y} width={bar.w} height={TIMELINE.barH} rx={4} fill={color}>
            <title>{tip}</title>
          </rect>
          <Note t={t} bar={bar} y={y} />
        </>
      )}
    </g>
  )
}

/** The main row's waiting label, or nothing at all when it would not fit in
    the widest gap — the hint above the chart carries the same total anyway. */
function WaitingLabel({ t, span, y }: { t: CcSessionThreadStat; span: TimelineSpan; y: number }) {
  const label = waitingLabelPlacement(t, span)
  if (label == null) return null
  return (
    <text x={label.x} y={y + 16} textAnchor="middle" className="cc-timeline-note">
      {label.text}
    </text>
  )
}

/** A subagent row's `<duration> · <description>`. Untrusted transcript text,
    so a text child; the placement (and any truncation) is decided in
    `sessionDetail.ts`, which is what keeps it out of the label gutter. */
function Note({ t, bar, y }: { t: CcSessionThreadStat; bar: TimelineRect; y: number }) {
  const note = timelineNotePlacement(t, bar)
  if (note == null) return null
  return (
    <text
      x={note.x}
      y={y + 16}
      textAnchor={note.anchor}
      className={note.inside ? 'cc-timeline-note-inside' : 'cc-timeline-note'}
    >
      {note.text}
    </text>
  )
}
