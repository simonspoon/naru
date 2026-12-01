// Pure helpers for the Agent watcher (naru tasks 2541, 3129,
// docs/agent-watcher.md) over the `/api/agents/orbit` feed: each running
// job's card and stage words, the sparkline points, the links, and the
// panels' collapse state. The page only draws.

import type { OrbitJob } from './types/OrbitJob'

const STAGE_WORDS: Record<string, string> = {
  recon: 'looking',
  plan: 'planning',
  build: 'building',
  review: 'reviewing',
  verify: 'testing',
  working: 'working',
}

/** A job's second line: what it is doing, in one or two words; a task with
 *  acceptance lines says how many of them have passed (naru task 3122). */
export function stageText(job: OrbitJob): string {
  if (job.state === 'waiting') return 'needs you'
  if (job.state === 'stalled') return 'stalled'
  if (job.state === 'idle') return 'idle'
  if (job.checks.length > 0) return `${passedCount(job)}/${job.checks.length} checks`
  return STAGE_WORDS[job.stage] ?? job.stage.toLowerCase()
}

const passedCount = (job: OrbitJob) => job.checks.filter((c) => c.status === 'pass').length

/** One running job's card (naru tasks 3122, 3129): a task's acceptance lines
 *  are its stages; a job with none shows only its stage words. */
export interface CheckCard {
  job: OrbitJob
  passed: number
  /** The card's edge: `fail` when any line failed, `done` when every line
   *  passed (and there is one), else `live`. */
  tone: 'fail' | 'done' | 'live'
}

/** A card for every running job, in feed order: tasks with or without
 *  acceptance lines, and workflow runs (which never carry lines). */
export function checkCards(jobs: OrbitJob[]): CheckCard[] {
  return jobs.map((job) => {
    const passed = passedCount(job)
    const n = job.checks.length
    const tone = job.checks.some((c) => c.status === 'fail') ? 'fail' : n > 0 && passed === n ? 'done' : 'live'
    return { job, passed, tone }
  })
}

/** `points` for an SVG polyline: `values` (0..max) spread over w × h, newest at the right. */
export function sparkPoints(values: number[], w: number, h: number, max = 100): string {
  if (values.length === 0) return ''
  const step = values.length > 1 ? w / (values.length - 1) : 0
  return values
    .map((v, i) => {
      const y = h - (Math.max(0, Math.min(v, max)) / max) * h
      return `${(values.length > 1 ? i * step : w).toFixed(1)},${y.toFixed(1)}`
    })
    .join(' ')
}

/** Percent of `used` over `total`, or null when either is unknown or total is 0. */
export function pct(used: number | null, total: number | null): number | null {
  if (used == null || total == null || total <= 0) return null
  return (used / total) * 100
}

function workflowHref(projectId: number | null, workflowId: number | null): string {
  const base = projectId == null ? '#/workflows' : `#/projects/${projectId}/workflows`
  return workflowId == null ? base : `${base}/${workflowId}`
}

function taskHref(projectId: number | null, id: number): string {
  return projectId == null ? `#/tasks/${id}` : `#/projects/${projectId}/tasks/${id}`
}

/** Where a job links: its task panel, or its workflow. */
export function jobHref(job: OrbitJob): string {
  return job.kind === 'workflow' ? workflowHref(job.projectId, job.workflowId) : taskHref(job.projectId, job.id)
}

/** Which watcher panel a collapse state belongs to (naru task 2563); only
 *  the stats strip collapses since the list became the panel (naru task 3129). */
export type WatchPanel = 'stats'

/** localStorage key holding a panel's collapsed state; absent = expanded. */
export const panelKey = (panel: WatchPanel) => `naru-watcher-${panel}-collapsed`

/** Whether `panel` was left collapsed in this browser; expanded when storage is unreadable. */
export function loadCollapsed(panel: WatchPanel): boolean {
  try {
    return localStorage.getItem(panelKey(panel)) === '1'
  } catch {
    return false
  }
}

export function saveCollapsed(panel: WatchPanel, collapsed: boolean): void {
  try {
    if (collapsed) localStorage.setItem(panelKey(panel), '1')
    else localStorage.removeItem(panelKey(panel))
  } catch {
    // Storage unavailable — the toggle just won't persist.
  }
}
