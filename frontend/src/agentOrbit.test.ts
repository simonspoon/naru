import { beforeEach, describe, expect, it } from 'vitest'
import { checkCards, jobHref, loadCollapsed, panelKey, pct, saveCollapsed, sparkPoints, stageText, stageTrail, stateText } from './agentOrbit'
import type { AcceptanceTick } from './types/AcceptanceTick'
import type { OrbitJob } from './types/OrbitJob'

function job(id: number, over: Partial<OrbitJob> = {}): OrbitJob {
  return {
    kind: 'task',
    id,
    workflowId: null,
    title: 'A fairly long task title',
    projectId: 2,
    projectName: 'naru-audio',
    color: '#3fb950',
    stage: 'build',
    stages: [],
    progress: 0.5,
    progressEstimated: true,
    state: 'working',
    sessionId: null,
    startedAt: null,
    agents: [],
    tools: [],
    checks: [],
    ...over,
  }
}

const THREE_CHECKS: AcceptanceTick[] = [
  { line: 1, text: 'tests pass', status: 'pass', proof: 'cargo test exit 0' },
  { line: 2, text: 'browser check', status: 'unticked', proof: null },
  { line: 3, text: 'docs updated', status: 'unticked', proof: null },
]

describe('stageText / stateText / stageTrail (naru task 3157)', () => {
  it('heads every job with its stage word, a task with checks too', () => {
    expect(stageText(job(1, { checks: THREE_CHECKS }))).toBe('Building')
    expect(stageText(job(1, { checks: THREE_CHECKS, stage: 'deploy' }))).toBe('Deploy')
    expect(stageText(job(1, { kind: 'workflow', stage: 'send brief' }))).toBe('Send brief')
  })

  it('uses the display vocabulary, any other word capitalised', () => {
    const words = ['recon', 'plan', 'build', 'review', 'verify', 'deploy', 'working', 'merge'].map((stage) => stageText(job(1, { stage })))
    expect(words).toEqual(['Recon', 'Planning', 'Building', 'Review', 'Testing', 'Deploy', 'Working', 'Merge'])
  })

  it('keeps a state that needs attention as a separate badge', () => {
    expect(stateText(job(1))).toBeNull()
    expect(stateText(job(1, { state: 'waiting' }))).toBe('needs you')
    expect(stateText(job(1, { state: 'stalled' }))).toBe('stalled')
    expect(stateText(job(1, { state: 'idle' }))).toBe('idle')
    expect(stageText(job(1, { state: 'waiting', checks: THREE_CHECKS }))).toBe('Building')
  })

  it('lists the trail in order with the current stage marked', () => {
    expect(stageTrail(job(1, { stage: 'review', stages: ['plan', 'build', 'review'] }))).toEqual([
      { word: 'Planning', current: false },
      { word: 'Building', current: false },
      { word: 'Review', current: true },
    ])
    expect(stageTrail(job(1))).toEqual([])
  })
})

describe('sparkPoints / pct', () => {
  it('maps values onto the box, clamped, newest at the right', () => {
    expect(sparkPoints([0, 50, 100, 150], 30, 10)).toBe('0.0,10.0 10.0,5.0 20.0,0.0 30.0,0.0')
    expect(sparkPoints([40], 30, 10)).toBe('30.0,6.0')
    expect(sparkPoints([], 30, 10)).toBe('')
  })

  it('is null when a figure is missing', () => {
    expect(pct(1, 4)).toBe(25)
    expect(pct(null, 4)).toBeNull()
    expect(pct(1, 0)).toBeNull()
  })
})

describe('jobHref', () => {
  it('links tasks to their panel and workflows to their editor', () => {
    expect(jobHref(job(5))).toBe('#/projects/2/tasks/5')
    expect(jobHref(job(5, { projectId: null }))).toBe('#/tasks/5')
    expect(jobHref(job(5, { kind: 'workflow', workflowId: 3, projectId: null }))).toBe('#/workflows/3')
    expect(jobHref(job(5, { kind: 'workflow', workflowId: null }))).toBe('#/projects/2/workflows')
  })
})

describe('watcher panel collapse state', () => {
  beforeEach(() => localStorage.clear())

  it('defaults expanded and round-trips', () => {
    expect(loadCollapsed('stats')).toBe(false)
    saveCollapsed('stats', true)
    expect(loadCollapsed('stats')).toBe(true)
    expect(localStorage.getItem(panelKey('stats'))).toBe('1')
    saveCollapsed('stats', false)
    expect(loadCollapsed('stats')).toBe(false)
    expect(localStorage.getItem(panelKey('stats'))).toBeNull()
  })
})

describe('checkCards (naru tasks 3122, 3129)', () => {
  it('gives every running job a card, in feed order, counting passes', () => {
    const cards = checkCards([job(1, { checks: THREE_CHECKS }), job(2), job(3, { kind: 'workflow' })])
    expect(cards.map((c) => [c.job.kind, c.job.id, c.passed, c.job.checks.length, c.tone])).toEqual([
      ['task', 1, 1, 3, 'live'],
      ['task', 2, 0, 0, 'live'],
      ['workflow', 3, 0, 0, 'live'],
    ])
  })

  it('tones a card fail on any failed line, done when every line passed', () => {
    const fail = THREE_CHECKS.map((c, i) => (i === 2 ? { ...c, status: 'fail' as const } : c))
    const done = THREE_CHECKS.map((c) => ({ ...c, status: 'pass' as const }))
    expect(checkCards([job(1, { checks: fail }), job(2, { checks: done })]).map((c) => c.tone)).toEqual(['fail', 'done'])
  })

  it('never tones a job with no lines done, and is empty when nothing runs', () => {
    expect(checkCards([job(1)])[0].tone).toBe('live')
    expect(checkCards([])).toEqual([])
  })
})
