import { useState } from 'react'
import { getAgentOrbit, getSystemStats } from '../api'
import { checkCards, jobHref, loadCollapsed, pct, saveCollapsed, sparkPoints, stageText, stageTrail, stateText, type CheckCard, type WatchPanel } from '../agentOrbit'
import type { SystemStats } from '../types/SystemStats'
import type { TickStatus } from '../types/TickStatus'
import { useFetch } from '../useFetch'

// Agent watcher (naru tasks 2541, 3129, 3157, docs/agent-watcher.md): every
// running job as a card headed by its stage word and stage trail, a task's
// acceptance checks behind a toggle, and the host sparklines. Drawing only — the cards come from agentOrbit.ts.

export function AgentWatcherView({ active = true }: { active?: boolean } = {}) {
  const poll = active ? 5000 : undefined
  const { data, error } = useFetch(getAgentOrbit, 'agent-orbit', { pollMs: poll })
  const { data: stats } = useFetch(getSystemStats, 'system-stats', { pollMs: poll })
  const [statsCollapsed, setStatsCollapsed] = usePanel('stats')

  if (error) return <div className="agent-watch"><p className="error">{error}</p></div>
  if (!data) return <div className="agent-watch"><p className="muted">Loading…</p></div>

  return (
    <div className="agent-watch">
      {!data.agentsAvailable && <p className="muted">Agent sessions unavailable: job states may be out of date.</p>}
      <CheckCards cards={checkCards(data.jobs)} />
      {stats && <StatGraphs stats={stats} collapsed={statsCollapsed} onToggle={() => setStatsCollapsed(!statsCollapsed)} />}
    </div>
  )
}

/** A side panel's collapsed state, remembered in this browser. */
function usePanel(panel: WatchPanel): [boolean, (collapsed: boolean) => void] {
  const [collapsed, setCollapsed] = useState(() => loadCollapsed(panel))
  const set = (next: boolean) => {
    setCollapsed(next)
    saveCollapsed(panel, next)
  }
  return [collapsed, set]
}

/** A panel's head: one button that collapses or expands it. */
function PanelToggle({ collapsed, onToggle, children }: { collapsed: boolean; onToggle: () => void; children: React.ReactNode }) {
  return (
    <button type="button" className="orbit-panel-toggle" aria-expanded={!collapsed} onClick={onToggle}>
      {children}
      <span className="orbit-panel-chevron" aria-hidden="true">{collapsed ? '▸' : '▾'}</span>
    </button>
  )
}

const CHECK_MARK: Record<TickStatus, string> = { pass: '✓', fail: '✕', unticked: '' }
const CHECK_WORD: Record<TickStatus, string> = { pass: 'passed', fail: 'failed', unticked: 'pending' }

/** Every running job as a card (naru tasks 3122, 3129, 3157): headed by its
 *  current stage word and the trail of stages it went through; a task's
 *  acceptance lines behind an `n/m checks` toggle, closed by default. */
function CheckCards({ cards }: { cards: CheckCard[] }) {
  return (
    <section className="orbit-checks">
      <h2 className="orbit-panel-title">Running ({cards.length})</h2>
      {cards.length === 0 ? (
        <p className="muted">Nothing running</p>
      ) : (
        <div className="orbit-check-grid">
          {cards.map((card) => (
            <JobCard key={`${card.job.kind}-${card.job.id}`} card={card} />
          ))}
        </div>
      )}
    </section>
  )
}

function JobCard({ card: { job, passed, tone } }: { card: CheckCard }) {
  const [open, setOpen] = useState(false)
  const state = stateText(job)
  const trail = stageTrail(job)
  const checksId = `orbit-checks-${job.kind}-${job.id}`
  return (
    <article className={`orbit-check-card ${tone}`} style={{ '--proj': job.color } as React.CSSProperties}>
      <div className="orbit-check-head">
        <a href={jobHref(job)} className="orbit-check-title" title={job.title}>
          {job.title}
        </a>
        {job.projectName && <span className="orbit-check-proj">{job.projectName}</span>}
      </div>
      <div className="orbit-check-status">
        <span className="orbit-check-stage">{stageText(job)}</span>
        {state && <span className={`orbit-check-state ${job.state}`}>{state}</span>}
        {job.checks.length > 0 && (
          <button
            type="button"
            className="orbit-check-toggle"
            aria-expanded={open}
            aria-controls={checksId}
            onClick={() => setOpen(!open)}
          >
            {passed}/{job.checks.length} checks
            <span className="orbit-panel-chevron" aria-hidden="true">{open ? '▾' : '▸'}</span>
          </button>
        )}
      </div>
      {trail.length > 0 && (
        <ol className="orbit-stage-trail" aria-label="Stages">
          {trail.map((s) => (
            <li key={s.word} className={s.current ? 'current' : undefined} aria-current={s.current ? 'step' : undefined}>
              {s.word}
            </li>
          ))}
        </ol>
      )}
      {open && job.checks.length > 0 && (
        <div id={checksId}>
          <div className="orbit-check-bar" aria-hidden="true">
            {job.checks.map((c) => (
              <i key={c.line} className={c.status} />
            ))}
          </div>
          <ol className="orbit-check-lines">
            {job.checks.map((c) => (
              <li key={c.line} className={c.status}>
                <span className="orbit-check-icon" role="img" aria-label={CHECK_WORD[c.status]}>
                  {CHECK_MARK[c.status]}
                </span>
                <span className="orbit-check-text">{c.text}</span>
                {c.proof && (
                  <code className="orbit-check-proof" title={c.proof}>
                    {c.proof}
                  </code>
                )}
              </li>
            ))}
          </ol>
        </div>
      )}
    </article>
  )
}

function StatGraphs({ stats, collapsed, onToggle }: { stats: SystemStats; collapsed: boolean; onToggle: () => void }) {
  const h = stats.history
  const mem = h.map((s) => pct(s.memUsedBytes, s.memTotalBytes) ?? 0)
  const gpu = h.flatMap((s) => (s.gpuPct == null ? [] : [s.gpuPct]))
  const disk = pct(stats.sample.diskUsedBytes, stats.sample.diskTotalBytes)
  const rows: { name: string; cls: string; values: number[] | null; now: number | null }[] = [
    { name: 'CPU', cls: 'cpu', values: h.map((s) => s.cpuPct), now: stats.sample.cpuPct },
    { name: 'MEM', cls: 'mem', values: mem, now: pct(stats.sample.memUsedBytes, stats.sample.memTotalBytes) },
    { name: 'GPU', cls: 'gpu', values: stats.gpuAvailable ? gpu : null, now: stats.gpuAvailable ? stats.sample.gpuPct : null },
  ]
  const now = (v: number | null) => (v == null ? '—' : `${Math.round(v)}%`)
  if (collapsed) {
    return (
      <section className="orbit-stats collapsed">
        <PanelToggle collapsed onToggle={onToggle}>
          <span className="sr-only">System stats</span>
          {[...rows.map((r) => ({ name: r.name, cls: r.cls, now: r.now })), { name: 'DISK', cls: 'disk', now: disk }].map((r) => (
            <span key={r.name} className={`orbit-stat-mini orbit-stat ${r.cls}`}>
              <span className="orbit-stat-name">{r.name}</span>
              <span className="orbit-stat-now">{now(r.now)}</span>
            </span>
          ))}
        </PanelToggle>
      </section>
    )
  }
  return (
    <section className="orbit-stats">
      <PanelToggle collapsed={false} onToggle={onToggle}>
        <span className="orbit-panel-title">System</span>
      </PanelToggle>
      {rows.map((r) => (
        <div key={r.name} className={`orbit-stat ${r.cls}`}>
          <span className="orbit-stat-name">{r.name}</span>
          {r.values ? (
            <svg className="orbit-spark" viewBox="0 0 120 30" preserveAspectRatio="none">
              <polyline points={sparkPoints(r.values, 120, 30)} />
            </svg>
          ) : (
            <span className="orbit-spark muted">unavailable</span>
          )}
          <span className="orbit-stat-now">{now(r.now)}</span>
        </div>
      ))}
      <div className="orbit-stat disk">
        <span className="orbit-stat-name">DISK</span>
        <span className="orbit-meter">
          <span style={{ width: `${disk ?? 0}%` }} />
        </span>
        <span className="orbit-stat-now">{now(disk)}</span>
      </div>
    </section>
  )
}
