import { useState } from 'react'
import { getAgentOrbit } from '../api'
import { checkCards, jobHref, stageText, stageTrail, stateText, type CheckCard } from '../agentOrbit'
import type { TickStatus } from '../types/TickStatus'
import { useFetch } from '../useFetch'

// Running Tasks, formerly the Agent watcher (naru tasks 2541, 3129, 3157,
// 3181, docs/agent-watcher.md): every running job as a card headed by its
// stage word and stage trail, a task's acceptance checks behind a toggle. The
// host sparklines moved to the System panel (SystemView.tsx, naru task 3181).
// Drawing only — the cards come from agentOrbit.ts.

export function AgentWatcherView({ active = true }: { active?: boolean } = {}) {
  const poll = active ? 5000 : undefined
  const { data, error } = useFetch(getAgentOrbit, 'agent-orbit', { pollMs: poll })

  if (error) return <div className="agent-watch"><p className="error">{error}</p></div>
  if (!data) return <div className="agent-watch"><p className="muted">Loading…</p></div>

  return (
    <div className="agent-watch">
      {!data.agentsAvailable && <p className="muted">Agent sessions unavailable: job states may be out of date.</p>}
      <CheckCards cards={checkCards(data.jobs)} />
    </div>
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
