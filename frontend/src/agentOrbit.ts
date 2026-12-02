// Pure helpers for the Agent watcher (naru tasks 2541, 3129,
// docs/agent-watcher.md) over the `/api/agents/orbit` feed: each running
// job's card and stage words, the sparkline points, the links, and the
// panels' collapse state. The page only draws.

import type { OrbitJob } from './types/OrbitJob'

const STAGE_WORDS: Record<string, string> = {
  recon: 'Recon',
  plan: 'Planning',
  build: 'Building',
  review: 'Review',
  verify: 'Testing',
  deploy: 'Deploy',
  working: 'Working',
}

/** A stage's display word (naru task 3157); any other word capitalised as given. */
export function stageWord(stage: string): string {
  return STAGE_WORDS[stage] ?? stage.charAt(0).toUpperCase() + stage.slice(1)
}

/** A job's headline: its current stage in one or two words, for every job,
 *  acceptance lines or not (naru task 3157). */
export function stageText(job: OrbitJob): string {
  return stageWord(job.stage)
}

/** The state badge beside the stage, or null while the job simply works. */
export function stateText(job: OrbitJob): string | null {
  if (job.state === 'waiting') return 'needs you'
  if (job.state === 'stalled') return 'stalled'
  if (job.state === 'idle') return 'idle'
  return null
}

/** The stages a task went through, in first-seen order, the current one marked. */
export function stageTrail(job: OrbitJob): { word: string; current: boolean }[] {
  return job.stages.map((s) => ({ word: stageWord(s), current: s === job.stage }))
}

const passedCount = (job: OrbitJob) => job.checks.filter((c) => c.status === 'pass').length

/** One running job's card (naru tasks 3122, 3129, 3157): headed by its stage
 *  word; a task's acceptance lines sit behind its checks toggle. */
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
