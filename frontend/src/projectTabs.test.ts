import { describe, expect, it } from 'vitest'
import { projectPageRoute, projectTabLabel } from './projectTabs'

describe('projectPageRoute (naru task 3073)', () => {
  it('names every project view', () => {
    expect(projectPageRoute('/projects/7')).toMatchObject({ projectId: 7, taskId: null, git: false, custom: false })
    expect(projectPageRoute('/projects/7/tasks/12')).toMatchObject({ projectId: 7, taskId: 12 })
    expect(projectPageRoute('/projects/7/workflows')).toMatchObject({ workflows: true, workflowId: null })
    expect(projectPageRoute('/projects/7/workflows/3')).toMatchObject({ workflows: true, workflowId: 3 })
    for (const v of ['git', 'files', 'artifacts', 'terminal', 'dashboard', 'settings'] as const) {
      const r = projectPageRoute(`/projects/7/${v}`)!
      expect(r[v]).toBe(true)
      expect(r.projectId).toBe(7)
    }
    expect(projectPageRoute('/projects/7/custom')).toMatchObject({ custom: true, taskId: null })
    expect(projectPageRoute('/projects/7/custom/tasks/4')).toMatchObject({ custom: true, taskId: 4 })
    expect(projectPageRoute('/projects/7/create-task')).toMatchObject({ createTask: true })
  })
  it('sets exactly one view flag', () => {
    const r = projectPageRoute('/projects/7/files')!
    const flags = (['workflows', 'git', 'files', 'artifacts', 'terminal', 'dashboard', 'settings', 'custom', 'createTask'] as const).filter((k) => r[k])
    expect(flags).toEqual(['files'])
  })
  it('is null for anything else', () => {
    for (const p of ['/', '/projects', '/projects/x', '/projects/7/nope', '/workflows/3', '/settings', '/tasks/4', ''])
      expect(projectPageRoute(p)).toBeNull()
  })
})

describe('projectTabLabel', () => {
  it('keeps a short name and cuts a long one to 25 characters with an ellipsis', () => {
    expect(projectTabLabel('naru')).toBe('naru')
    expect(projectTabLabel('x'.repeat(25))).toBe('x'.repeat(25))
    expect(projectTabLabel('x'.repeat(26))).toBe(`${'x'.repeat(24)}…`)
  })
})
