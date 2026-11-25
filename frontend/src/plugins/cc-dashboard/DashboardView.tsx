import { useState } from 'react'
import { getCcDashboard, getCcLive, getCcScorecard, getCcUsage, getProjectCcDashboard } from './data'
import { Donut, DivergingBars, Sparkbars, type Slice } from '../../components/charts'
import { DataTable, Kpi } from '../../components/ccTable'
import type { CcOrigin } from '../../ccOrigin'
import { go } from './nav'
import { sessionRoute, tabRoute } from './route'
import {
  changeDate,
  fmtModelChange,
  fmtRunCost,
  fmtTaskOutcome,
  fmtTurns,
  fmtWall,
  scorecardRowKey,
  sortedChanges,
} from '../../ccScorecard'
import { CC_TABS, ccTabLabel, type CcTab } from '../../ccTab'
import { boardCountBadge } from '../../liveBoard'
import { shortModel } from '../../sessionGraph'
// Formatters and the token palette live in the unit-tested module and are
// shared with the session detail page — two copies of `fmtTok` is exactly the
// drift the `shortModel` note below warns about.
import { TOK, fmtInt, fmtPct, fmtTok, fmtUsd } from '../../sessionDetail'
import type { CcDashboard } from '../../types/CcDashboard'
import type { CcLiveSession } from '../../types/CcLiveSession'
import type { CcUsageWindow } from '../../types/CcUsageWindow'
import { useViewContext } from './context'
import { useFetch } from '../../useFetch'
import { usagePct, usageSeverity } from '../../usageMeter'

// CC Dashboard: telemetry over Claude Code's own session transcripts — sessions,
// token usage, models, skills, agents, and estimated cost. Read-only; it reads
// ~/.claude/projects via the API, not the mesa store. The headline use is
// optimizing skills/agents (which burn the most tokens per use).

// The `cc-*` tokens are not fixed spans: they scope the dashboard to the
// Claude Code subscription window that is open *right now*, cut off at the
// reset time the live usage endpoint reports. With no such window open (or
// that endpoint unavailable) the route answers `unavailable` and the page
// shows the error it already renders for any failed fetch.
const WINDOWS: { id: string; label: string }[] = [
  { id: '7d', label: '7 days' },
  { id: '30d', label: '30 days' },
  { id: '90d', label: '90 days' },
  { id: 'all', label: 'All time' },
  { id: 'cc-5h', label: 'Current 5H CC session' },
  { id: 'cc-7d', label: 'Current 7D CC session' },
]

// Donut palette for the model split.
const PALETTE = [
  'var(--cyan)',
  'var(--magenta)',
  'var(--green)',
  'var(--amber)',
  'var(--red)',
  '#7a8cff',
  '#5d7f8f',
]

// The dashboard's own coarse minutes/hours reading, kept local: the detail
// page's `fmtDuration` also spells sub-minute spans in seconds, which is a
// change to what these cells say and not this story's business.
const fmtMin = (n: number) =>
  n >= 60 ? `${(n / 60).toFixed(1)}h` : `${Math.round(n)}m`
const fmtAgo = (s: number) =>
  s < 60 ? `${s}s ago` : s < 3600 ? `${Math.floor(s / 60)}m ago` : `${Math.floor(s / 3600)}h ago`
// `shortModel` lives in sessionGraph.ts (the unit-tested module) rather than
// here: two same-named model shorteners in one feature is exactly the kind of
// drift where one gets fixed and the other keeps the old reading.
const modelLabel = (m: string) => shortModel(m) ?? m

// The dashboard is split into an overview (charts + KPIs, plus the live and
// subscription cards) and three table sub-pages (`CcTab`, `ccTab.ts`). All
// share one windowed fetch; the route picks which body renders. The window
// selector stays on every page.

/**
 * `projectId` switches the view into project-scoped mode: it fetches from
 * `GET /api/projects/{id}/cc` instead of the global `GET /api/cc` and hides
 * widgets that are inherently account-wide rather than per-project — Live
 * Sessions and Subscription Limits read separate, unscoped endpoints
 * (`/api/cc/live`, `/api/cc/usage`) that have no project filter, so showing
 * them under a single project's dashboard would silently display every
 * project's data there, which is misleading rather than merely redundant.
 * The Projects breakdown sub-table is dropped for the same reason the spec
 * calls out explicitly (Must #6): once already scoped to one project, a
 * table of per-project totals is noise. `tab` is still driven by the caller
 * (story 275 wires the project page's tab list); this component defensively
 * omits the Projects panel regardless of which tab is requested. Scoped mode
 * has no tab picker of its own (the caller always passes `tab="overview"`),
 * so the Sessions sub-view — the capped most-recent session rows, otherwise
 * reached via its own `#/cc/sessions` route — renders inline underneath the
 * KPIs/charts on that one page instead of behind a tab.
 */
export function DashboardView({ tab, projectId }: { tab: CcTab; projectId?: number }) {
  const [window, setWindow] = useState('30d')
  const scoped = projectId != null
  const { data, error } = useFetch(
    () => (scoped ? getProjectCcDashboard(projectId, window) : getCcDashboard(window)),
    scoped ? `cc-project-${projectId}-${window}` : `cc-${window}`,
    { pollMs: 20000 },
  )
  // What the person is looking at (mesa task 888): which panel of the
  // dashboard, and — on the project-scoped copy — which project it is scoped
  // to. Nothing here reads the project's *name*, so only its id is reported;
  // the tab is the sayable half.
  // `naru.setContext` carries a label and a detail only, so the project id
  // the old context reported is not sent.
  useViewContext(null, tab)

  return (
    <div className="cc-dashboard-page">
      <div className="cc-head">
        <h1>{scoped ? 'Dashboard' : 'CC Dashboard'}</h1>
        <select
          className="cc-window-select"
          aria-label="Timeframe"
          value={window}
          onChange={(e) => setWindow(e.target.value)}
        >
          {WINDOWS.map((w) => (
            <option key={w.id} value={w.id}>
              {w.label}
            </option>
          ))}
        </select>
      </div>
      {/* The tab strip (mesa task 1159), the Settings page's shape: only on
          the global dashboard, since scoped mode has no tab picker (see the
          component comment above). */}
      {!scoped && (
        <div className="tabs">
          {CC_TABS.map((t) => (
            <button
              key={t}
              className={t === tab ? 'active' : ''}
              onClick={() => {
                if (t !== tab) go(tabRoute(t))
              }}
            >
              {ccTabLabel(t)}
            </button>
          ))}
        </div>
      )}
      {tab === 'overview' && (
        <p className="muted">
          Telemetry from Claude Code session transcripts
          {scoped ? ' for this project' : ''}. Costs are estimates from a
          static price table.
        </p>
      )}

      {error && <p className="error">{error}</p>}

      {tab === 'overview' && !scoped && (
        <div className="cc-top">
          <LiveSessions />
          <SubscriptionCard />
        </div>
      )}

      {!data && !error && <p className="muted">Loading…</p>}
      {data && tab === 'overview' && <Overview data={data} />}
      {data && tab === 'overview' && scoped && <SessionsPanel data={data} origin={projectId ?? null} />}
      {data && tab === 'skills-agents' && <SkillsAgents data={data} />}
      {data && tab === 'projects' && !scoped && <ProjectsPanel data={data} />}
      {data && tab === 'sessions' && <SessionsPanel data={data} origin={projectId ?? null} />}
    </div>
  )
}

// The daily diverging-bar chart. Cache (read + write) stacks upward on the
// right-axis scale, input/output stacks downward on the left-axis scale —
// independent scales so the small in/out series stays legible next to the
// much larger cache series.
function DailyChart({ data }: { data: CcDashboard }) {
  const bars = data.daily.map((d) => ({
    label: d.date,
    up: [
      { label: TOK.cache_read.label, value: d.tokens.cache_read, color: TOK.cache_read.color },
      { label: TOK.cache_creation.label, value: d.tokens.cache_creation, color: TOK.cache_creation.color },
    ],
    down: [
      { label: TOK.input.label, value: d.tokens.input, color: TOK.input.color },
      { label: TOK.output.label, value: d.tokens.output, color: TOK.output.color },
    ],
  }))
  const upMax = Math.max(0, ...bars.map((b) => b.up.reduce((s, x) => s + x.value, 0)))
  const downMax = Math.max(0, ...bars.map((b) => b.down.reduce((s, x) => s + x.value, 0)))

  return (
    <>
      <Legend />
      <div className="cc-diverge">
        <div className="cc-diverge-axis" aria-hidden>
          <span className="unit" />
          <span>0</span>
          <span className="cap">
            {fmtTok(downMax)}
            <em>in/out</em>
          </span>
        </div>
        <DivergingBars bars={bars} height={120} />
        <div className="cc-diverge-axis right" aria-hidden>
          <span className="cap">
            {fmtTok(upMax)}
            <em>cache</em>
          </span>
          <span>0</span>
          <span className="unit" />
        </div>
      </div>
      <div className="cc-axis">
        <span>{data.daily[0]?.date ?? ''}</span>
        <span>{data.daily[data.daily.length - 1]?.date ?? ''}</span>
      </div>
    </>
  )
}

// ---- Subscription limits ----
//
// Live Claude Code plan-limit utilization (5-hour + weekly windows, reset
// times, extra-usage credits), fetched from Anthropic's usage endpoint via the
// API (which reuses the local OAuth token). Polled on the server's cache TTL.
// `utilization` is already a 0–100 percentage of the plan limit.

// "resets in 1h 48m" / "2d 4h"; collapses to a coarse unit past a day.
function fmtReset(iso: string): string {
  const ms = new Date(iso).getTime() - Date.now()
  if (Number.isNaN(ms)) return ''
  if (ms <= 0) return 'resetting…'
  const mins = Math.floor(ms / 60000)
  if (mins < 60) return `resets in ${mins}m`
  const hrs = Math.floor(mins / 60)
  if (hrs < 24) return `resets in ${hrs}h ${mins % 60}m`
  return `resets in ${Math.floor(hrs / 24)}d ${hrs % 24}h`
}

function UsageBar({ label, w }: { label: string; w: CcUsageWindow }) {
  // Shared with the header's chips (mesa task 834) so the two surfaces can
  // never disagree on a percentage or a colour band.
  const pct = usagePct(w) ?? 0
  const sev = usageSeverity(pct)
  // Guard on the formatted output, not just presence: a present-but-unparseable
  // resets_at yields '' and should hide the row, not render an empty div.
  const reset = w.resets_at ? fmtReset(w.resets_at) : ''
  return (
    <div className="cc-sub-row">
      <div className="cc-sub-rowtop">
        <span className="cc-sub-label">{label}</span>
        <span className="cc-sub-pct">{pct.toFixed(0)}%</span>
      </div>
      <div className="cc-sub-track">
        <div className={`cc-sub-fill ${sev}`} style={{ width: `${pct}%` }} />
      </div>
      {reset && <div className="cc-sub-reset">{reset}</div>}
    </div>
  )
}

function SubscriptionCard() {
  // Poll on the server's cache TTL (60s); each miss hits Anthropic's endpoint.
  const { data, error } = useFetch(getCcUsage, 'cc-usage', { pollMs: 60000 })
  return (
    <section className="cc-panel cc-sub">
      <div className="cc-sub-head">
        <h2>Subscription Limits</h2>
        {data?.plan_tier && <span className="cc-badge">{data.plan_tier}</span>}
      </div>
      {error ? (
        <p className="muted cc-hint">
          Usage unavailable — {error}
        </p>
      ) : !data ? (
        <p className="muted">Loading…</p>
      ) : (
        <>
          {data.five_hour && <UsageBar label="5-hour session" w={data.five_hour} />}
          {data.seven_day && <UsageBar label="Weekly · all models" w={data.seven_day} />}
          {data.seven_day_opus && <UsageBar label="Weekly · Opus" w={data.seven_day_opus} />}
          {data.seven_day_sonnet && (
            <UsageBar label="Weekly · Sonnet" w={data.seven_day_sonnet} />
          )}
          {data.extra_usage?.is_enabled && (
            <div className="cc-sub-extra muted">
              Extra-usage credits on · {fmtUsd(data.extra_usage.used_credits)} used
            </div>
          )}
          <div className="cc-sub-foot muted">live from Anthropic · % of plan limit</div>
        </>
      )}
    </section>
  )
}

// ---- Live sessions ----
//
// A near-real-time view of sessions with transcript activity in the last N
// minutes, polled every 5s on its own (cheap) endpoint so it stays fresh
// without re-parsing the whole dashboard. Each session shows a per-minute token
// "heartbeat" plus active/idle status (active = an event within ~90s).

const LIVE_WINDOWS: { m: number; label: string }[] = [
  { m: 15, label: '15m' },
  { m: 60, label: '1h' },
]

function LiveSessions() {
  const [mins, setMins] = useState(15)
  const { data, error } = useFetch(() => getCcLive(mins), `cc-live-${mins}`, {
    pollMs: 5000,
  })

  return (
    <section className="cc-panel cc-live">
      <div className="cc-live-head">
        <h2>
          <span className={`live-dot ${data && data.active_count > 0 ? 'on' : 'off'}`} />
          Live Sessions
        </h2>
        <div className="cc-live-meta">
          {data && (
            <>
              <span>
                <strong>{fmtInt(data.active_count)}</strong> active
              </span>
              <span>
                <strong>{fmtInt(data.live_count)}</strong> live
              </span>
              <span>
                <strong>{fmtTok(Math.round(data.tokens_per_min))}</strong>/min
              </span>
              <span>
                <strong>{fmtUsd(data.est_cost_usd)}</strong>
              </span>
            </>
          )}
          <div className="cc-window">
            {LIVE_WINDOWS.map((w) => (
              <button
                key={w.m}
                type="button"
                className={w.m === mins ? 'active' : ''}
                onClick={() => setMins(w.m)}
              >
                {w.label}
              </button>
            ))}
          </div>
        </div>
      </div>
      <p className="muted cc-hint">
        Sessions active in the last {mins < 60 ? `${mins} minutes` : `${mins / 60} hour`}.
        Refreshes every 5s; the bars are tokens per minute.
      </p>

      {error ? (
        <p className="error">{error}</p>
      ) : !data ? (
        <p className="muted">Loading…</p>
      ) : data.sessions.length === 0 ? (
        <p className="muted">No sessions active in this window.</p>
      ) : (
        <div className="cc-live-list">
          {data.sessions.map((s) => (
            <LiveCard key={s.session_id} s={s} />
          ))}
        </div>
      )}
    </section>
  )
}

function LiveCard({ s }: { s: CcLiveSession }) {
  const active = s.status === 'active'
  return (
    <div className={`cc-live-card ${active ? 'active' : 'idle'}`}>
      <div className="cc-live-card-top">
        <span className={`live-dot ${active ? 'on' : 'idle'}`} title={s.status} />
        <span className="cc-live-project" title={s.cwd ?? undefined}>
          {s.project ?? '—'}
        </span>
        {s.git_branch && <span className="cc-live-branch">{s.git_branch}</span>}
        {s.used_subagent && <span className="cc-badge">subagent</span>}
        <span className="cc-live-models">{s.models.map(modelLabel).join(', ')}</span>
        <span className="cc-live-ago">{fmtAgo(s.idle_seconds)}</span>
      </div>
      <Sparkbars values={s.spark} color={active ? 'var(--green)' : 'var(--amber)'} />
      <div className="cc-live-stats">
        <span>
          <em>{fmtInt(s.messages)}</em> msgs
        </span>
        <span>
          <em>{fmtTok(s.total_tokens)}</em> tok
        </span>
        <span>
          <em>{fmtUsd(s.est_cost_usd)}</em>
        </span>
      </div>
      {s.subagents.length > 0 && (
        <div className="cc-live-subs">
          {s.subagents.map((sa) => (
            <div className="cc-live-sub" key={sa.agent_id}>
              <span className="live-dot on" title="running" />
              <span className="cc-live-sub-name">{sa.agent ?? 'subagent'}</span>
              {sa.skill && <span className="cc-live-sub-skill">/{sa.skill}</span>}
              {sa.models.length > 0 && (
                <span className="cc-live-sub-models">{sa.models.map(modelLabel).join(', ')}</span>
              )}
              <span className="cc-live-sub-tok">{fmtTok(sa.total_tokens)} tok</span>
              <span className="cc-live-sub-ago">{fmtAgo(sa.idle_seconds)}</span>
            </div>
          ))}
        </div>
      )}
    </div>
  )
}

// Overview (#/cc): the model donut, daily-usage chart, and headline KPI cards.
function Overview({ data }: { data: CcDashboard }) {
  const o = data.overview

  // Model split donut (top models by tokens; rest folded into "other").
  const modelSlices: Slice[] = data.models.slice(0, 6).map((m, i) => ({
    label: m.model,
    value: m.total_tokens,
    color: PALETTE[i % PALETTE.length],
  }))
  const restTokens = data.models
    .slice(6)
    .reduce((s, m) => s + m.total_tokens, 0)
  if (restTokens > 0)
    modelSlices.push({ label: 'other', value: restTokens, color: '#3a4a55' })

  return (
    <>
      <div className="cc-grid">
        <section className="cc-panel">
          <h2>Models</h2>
          <div className="cc-donut-wrap">
            <Donut slices={modelSlices} />
            <ul className="cc-legend-list">
              {modelSlices.map((s) => (
                <li key={s.label}>
                  <span className="swatch" style={{ background: s.color }} />
                  <span className="cc-legend-name">{s.label}</span>
                  <span className="num">{fmtTok(s.value)}</span>
                </li>
              ))}
            </ul>
          </div>
        </section>

        <section className="cc-panel cc-daily">
          <h2>Daily token usage</h2>
          <DailyChart data={data} />
        </section>
      </div>

      <div className="cc-kpis">
        <Kpi label="Sessions" value={fmtInt(o.sessions)} sub={`${o.active_days} active days`} />
        <Kpi label="Messages" value={fmtInt(o.messages)} sub={`${fmtInt(Math.round(o.avg_tokens_per_session))} tok/session`} />
        <Kpi label="Tokens" value={fmtTok(o.total_tokens)} sub={`${fmtTok(o.tokens.input)} in · ${fmtTok(o.tokens.output)} out`} />
        <Kpi
          label="Est. cost"
          value={fmtUsd(o.est_cost_usd)}
          sub={[
            o.headless_cost_usd > 0 ? `incl. ${fmtUsd(o.headless_cost_usd)} headless` : 'estimated',
            // Models no price row matches count $0 (naru task 2603): say so.
            o.unpriced_models.length > 0 ? `unpriced ($0): ${o.unpriced_models.join(', ')}` : '',
          ].filter(Boolean).join(' · ')}
        />
        <Kpi label="Cache hit" value={fmtPct(o.cache_hit_ratio)} sub={`${fmtTok(o.tokens.cache_read)} cached`} />
        <Kpi label="Avg session" value={fmtMin(o.avg_session_minutes)} sub={`median ${fmtMin(o.median_session_minutes)}`} />
      </div>
    </>
  )
}

// Skills/Agents (#/cc/skills-agents): the two attribution tables side by side.
function SkillsAgents({ data }: { data: CcDashboard }) {
  return (
    <>
      <SkillsAgentsPair data={data} />
      <Scorecard />
    </>
  )
}

// Scorecard (mesa task 1514): subagent runs grouped by (agent, model), with n
// first because a mean over two runs is a hunch, not a comparison. Effort is
// in no transcript, so it shows only on the change list beneath.
function Scorecard() {
  const [since, setSince] = useState('')
  const [until, setUntil] = useState('')
  const { data, error } = useFetch(
    () => getCcScorecard(since, until),
    `cc-scorecard-${since}-${until}`,
    { pollMs: 20000 },
  )
  return (
    <section className="cc-panel">
      <h2>Scorecard</h2>
      <p className="muted cc-hint">
        Subagent runs by agent and model, bounded by run start. Judge a row by
        its n before its mean. Task outcome counts only runs whose session was
        started on a task: done counts tasks done now, not whether that run
        finished them, and a retried task credits every session that worked on
        it, so it is not a per-model success rate; requeued counts moves back
        to queued/backlog since the run started. Model changes are not date-filtered.
      </p>
      <p className="cc-hint">
        <label>
          since <input type="date" value={since} onChange={(e) => setSince(e.target.value)} />
        </label>{' '}
        <label>
          until (exclusive) <input type="date" value={until} onChange={(e) => setUntil(e.target.value)} />
        </label>
      </p>
      {error && <p className="error">{error}</p>}
      {data && (
        <>
          <DataTable
            rows={data.rows}
            rowKey={scorecardRowKey}
            initialKey="agent"
            initialDir="asc"
            empty="No agent runs in this range."
            cols={[
              { key: 'agent', label: 'Agent', render: (r) => r.agent, sort: (r) => r.agent },
              { key: 'model', label: 'Model', render: (r) => <span title={r.model}>{shortModel(r.model)}</span>, sort: (r) => r.model },
              { key: 'runs', label: 'n', numeric: true, render: (r) => <strong>{fmtInt(r.runs)}</strong>, sort: (r) => r.runs },
              { key: 'cost', label: '$/run', numeric: true, render: (r) => fmtRunCost(r.cost_per_run), sort: (r) => r.cost_per_run },
              { key: 'turns', label: 'Turns/run', numeric: true, render: (r) => fmtTurns(r.turns_per_run), sort: (r) => r.turns_per_run },
              { key: 'wall', label: 'Wall/run (median)', numeric: true, render: (r) => fmtWall(r.wall_secs_median), sort: (r) => r.wall_secs_median },
              { key: 'total', label: 'Total $', numeric: true, render: (r) => fmtUsd(r.total_cost), sort: (r) => r.total_cost },
              { key: 'outcome', label: 'Task outcome', render: (r) => fmtTaskOutcome(r), sort: (r) => (r.task_runs === 0 ? -1 : r.task_done / r.task_runs) },
            ]}
          />
          {data.model_changes.length > 0 && (
            <>
              <h3>Model changes</h3>
              <ul className="cc-legend">
                {sortedChanges(data.model_changes).map((c, i) => (
                  <li key={`${c.agent}-${c.at}-${i}`}>
                    <span className="num">{changeDate(c)}</span>{' '}
                    <span className="cc-legend-name">{c.agent}</span> {fmtModelChange(c)}
                  </li>
                ))}
              </ul>
            </>
          )}
        </>
      )}
    </section>
  )
}

function SkillsAgentsPair({ data }: { data: CcDashboard }) {
  return (
    <div className="cc-pair">
      <section className="cc-panel">
        <h2>Skills</h2>
        <p className="muted cc-hint">
          Where token spend goes by skill — the lever for optimization. Click a
          column to sort.
        </p>
        <DataTable
          rows={data.skills}
          rowKey={(s) => s.skill}
          initialKey="tokens"
          empty="No skill-attributed usage in this window."
          cols={[
            { key: 'skill', label: 'Skill', render: (s) => s.skill, sort: (s) => s.skill },
            { key: 'sessions', label: 'Sessions', numeric: true, render: (s) => fmtInt(s.sessions), sort: (s) => s.sessions },
            { key: 'messages', label: 'Msgs', numeric: true, render: (s) => fmtInt(s.messages), sort: (s) => s.messages },
            { key: 'tokens', label: 'Tokens', numeric: true, render: (s) => fmtTok(s.total_tokens), sort: (s) => s.total_tokens },
            { key: 'avg', label: 'Avg/msg', numeric: true, render: (s) => fmtTok(Math.round(s.total_tokens / Math.max(1, s.messages))), sort: (s) => s.total_tokens / Math.max(1, s.messages) },
            { key: 'cost', label: 'Est. cost', numeric: true, render: (s) => fmtUsd(s.est_cost_usd), sort: (s) => s.est_cost_usd },
          ]}
        />
      </section>

      <section className="cc-panel">
        <h2>Agents</h2>
        <p className="muted cc-hint">Usage by subagent (attributionAgent).</p>
        <DataTable
          rows={data.agents}
          rowKey={(a) => a.agent}
          initialKey="tokens"
          empty="No agent-attributed usage in this window."
          cols={[
            { key: 'agent', label: 'Agent', render: (a) => a.agent, sort: (a) => a.agent },
            { key: 'sessions', label: 'Sessions', numeric: true, render: (a) => fmtInt(a.sessions), sort: (a) => a.sessions },
            { key: 'messages', label: 'Msgs', numeric: true, render: (a) => fmtInt(a.messages), sort: (a) => a.messages },
            { key: 'tokens', label: 'Tokens', numeric: true, render: (a) => fmtTok(a.total_tokens), sort: (a) => a.total_tokens },
            { key: 'cost', label: 'Est. cost', numeric: true, render: (a) => fmtUsd(a.est_cost_usd), sort: (a) => a.est_cost_usd },
          ]}
        />
      </section>
    </div>
  )
}

// Projects (#/cc/projects): token spend grouped by working directory.
function ProjectsPanel({ data }: { data: CcDashboard }) {
  return (
    <section className="cc-panel">
      <h2>Projects</h2>
      <DataTable
        rows={data.projects}
        rowKey={(p) => p.path}
        initialKey="tokens"
        empty="No project activity in this window."
        cols={[
          { key: 'project', label: 'Project', render: (p) => <span title={p.path}>{p.project}</span>, sort: (p) => p.project },
          { key: 'sessions', label: 'Sessions', numeric: true, render: (p) => fmtInt(p.sessions), sort: (p) => p.sessions },
          { key: 'messages', label: 'Msgs', numeric: true, render: (p) => fmtInt(p.messages), sort: (p) => p.messages },
          { key: 'tokens', label: 'Tokens', numeric: true, render: (p) => fmtTok(p.total_tokens), sort: (p) => p.total_tokens },
          { key: 'cost', label: 'Est. cost', numeric: true, render: (p) => fmtUsd(p.est_cost_usd), sort: (p) => p.est_cost_usd },
        ]}
      />
    </section>
  )
}

// Sessions (#/cc/sessions): the capped most-recent session rows. `origin` is
// the project this table is scoped to, if any — carried into every row link so
// the detail page's back link returns here rather than to the global Sessions
// table (mesa task 1234).
function SessionsPanel({ data, origin }: { data: CcDashboard; origin: CcOrigin }) {
  const o = data.overview
  return (
    <section className="cc-panel">
      <h2>Sessions</h2>
      <p className="muted cc-hint">
        {data.sessions.length < o.sessions
          ? `Showing ${data.sessions.length} of ${fmtInt(o.sessions)} (most recent).`
          : `${data.sessions.length} sessions.`}
      </p>
      <DataTable
        rows={data.sessions}
        rowKey={(s) => s.session_id}
        rowHref={(s) => sessionRoute(s.session_id, origin)}
        onNavigate={go}
        initialKey="start"
        empty="No sessions in this window."
        cols={[
          { key: 'start', label: 'Started', render: (s) => s.start.replace('T', ' ').slice(0, 16), sort: (s) => s.start },
          {
            key: 'project',
            label: 'Project',
            // A headless `claude -p` call (naru task 1774) has no project;
            // its ledger source rides in git_branch as `headless:<source>`.
            render: (s) =>
              s.entrypoint === 'headless' ? (
                <>
                  <span className="cc-badge">headless</span> {(s.git_branch ?? '').replace(/^headless:/, '')}
                </>
              ) : (
                (s.project ?? '—')
              ),
            sort: (s) => s.project ?? '',
          },
          { key: 'agent', label: 'Agent', render: (s) => s.main_agent ?? '—', sort: (s) => s.main_agent ?? '' },
          { key: 'models', label: 'Model(s)', render: (s) => s.models.map(modelLabel).join(', ') },
          { key: 'dur', label: 'Duration', numeric: true, render: (s) => fmtMin(s.duration_minutes), sort: (s) => s.duration_minutes },
          { key: 'msgs', label: 'Msgs', numeric: true, render: (s) => fmtInt(s.messages), sort: (s) => s.messages },
          { key: 'tokens', label: 'Tokens', numeric: true, render: (s) => fmtTok(s.total_tokens), sort: (s) => s.total_tokens },
          { key: 'cost', label: 'Est. cost', numeric: true, render: (s) => fmtUsd(s.est_cost_usd), sort: (s) => s.est_cost_usd },
          {
            // Whether this session drove a `naru live` conversation that
            // pushed whiteboards (mesa task 1448) — a badge, not a column of
            // its own for every row, since most sessions are not live
            // drivers at all.
            key: 'boards',
            label: 'Boards',
            render: (s) => {
              const badge = boardCountBadge(s.live_board_count)
              return badge ? <span className="cc-badge">{badge}</span> : '—'
            },
            sort: (s) => s.live_board_count ?? 0,
          },
        ]}
      />
    </section>
  )
}

function Legend() {
  return (
    <ul className="cc-legend">
      {Object.values(TOK).map((t) => (
        <li key={t.label}>
          <span className="swatch" style={{ background: t.color }} />
          {t.label}
        </li>
      ))}
    </ul>
  )
}
