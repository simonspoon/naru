import { useState } from 'react'
import { getSystemStats } from '../api'
import { loadCollapsed, pct, saveCollapsed, sparkPoints, type WatchPanel } from '../agentOrbit'
import type { SystemStats } from '../types/SystemStats'
import { useFetch } from '../useFetch'

// The System panel (naru task 3181, docs/dock.md): the host's CPU, memory,
// GPU and disk sparklines, moved out of Running Tasks unchanged. Polls only
// while the panel is visible.

export function SystemView({ active = true }: { active?: boolean } = {}) {
  const poll = active ? 5000 : undefined
  const { data: stats, error } = useFetch(getSystemStats, 'system-stats', { pollMs: poll })
  const [statsCollapsed, setStatsCollapsed] = usePanel('stats')

  if (error) return <div className="agent-watch"><p className="error">{error}</p></div>
  if (!stats) return <div className="agent-watch"><p className="muted">Loading…</p></div>

  return (
    <div className="agent-watch">
      <StatGraphs stats={stats} collapsed={statsCollapsed} onToggle={() => setStatsCollapsed(!statsCollapsed)} />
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
