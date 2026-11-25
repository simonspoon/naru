import { beforeEach, describe, expect, it } from 'vitest'
import {
  getLastProjectTab,
  pluginHref,
  rememberPluginView,
  projectHref,
  projectTabFromPath,
  projectViewFromPath,
  rememberView,
} from './lastView'

beforeEach(() => localStorage.clear())

describe('projectTabFromPath', () => {
  it('maps each project tab route to its tab', () => {
    expect(projectTabFromPath('/projects/7')).toBe('board')
    expect(projectTabFromPath('/projects/7/dashboard')).toBe('dashboard')
    expect(projectTabFromPath('/projects/7/workflows')).toBe('workflows')
    expect(projectTabFromPath('/projects/7/git')).toBe('git')
    expect(projectTabFromPath('/projects/7/files')).toBe('files')
    expect(projectTabFromPath('/projects/7/terminal')).toBe('terminal')
    expect(projectTabFromPath('/projects/7/settings')).toBe('settings')
  })

  it('remembers the tab, never the deep id', () => {
    expect(projectTabFromPath('/projects/7/workflows/3')).toBe('workflows')
    expect(projectTabFromPath('/projects/7/tasks/12')).toBe('board')
    expect(projectTabFromPath('/projects/7/create-task')).toBe('board')
  })

  it('is null for anything that is not a project route', () => {
    for (const p of ['/', '/inbox', '/settings', '/terminal', '/cc', '/projects']) {
      expect(projectTabFromPath(p)).toBeNull()
    }
  })
})

describe('projectViewFromPath', () => {
  it('keeps the project id alongside the tab', () => {
    expect(projectViewFromPath('/projects/7')).toEqual({ id: 7, tab: 'board' })
    expect(projectViewFromPath('/projects/9/files')).toEqual({ id: 9, tab: 'files' })
    expect(projectViewFromPath('/projects/12/workflows/3')).toEqual({
      id: 12,
      tab: 'workflows',
    })
    expect(projectViewFromPath('/projects/7/tasks/12')).toEqual({ id: 7, tab: 'board' })
  })

  it('is null for anything that is not a project route', () => {
    for (const p of ['/', '/inbox', '/cc', '/projects']) {
      expect(projectViewFromPath(p)).toBeNull()
    }
  })
})

describe('rememberView', () => {
  it('records the project tab', () => {
    rememberView('/projects/7/files')
    expect(getLastProjectTab(7)).toBe('files')
  })

  it('keeps one tab per project', () => {
    rememberView('/projects/7/terminal')
    rememberView('/projects/9/files')
    expect(getLastProjectTab(7)).toBe('terminal')
    expect(getLastProjectTab(9)).toBe('files')
    expect(getLastProjectTab(11)).toBe('board')
  })

  it('records a return to the board', () => {
    rememberView('/projects/7/files')
    rememberView('/projects/7')
    expect(getLastProjectTab(7)).toBe('board')
  })

  it('drops 694s single-tab key on the first write', () => {
    localStorage.setItem('mesa-last-project-tab', 'files')
    rememberView('/projects/7/git')
    expect(localStorage.getItem('mesa-last-project-tab')).toBeNull()
  })

  it('records nothing for non-project routes', () => {
    rememberView('/projects/7/git')
    for (const p of ['/inbox', '/settings', '/terminal', '/']) rememberView(p)
    expect(getLastProjectTab(7)).toBe('git')
  })
})

describe('stored value', () => {
  it('falls back to board when absent, unknown or corrupt', () => {
    expect(getLastProjectTab(7)).toBe('board')
    for (const bad of ['', 'wat', 'null', '[]', '"files"', '{"7":5}', '{"7":"wat"}']) {
      localStorage.setItem('mesa-last-project-tabs', bad)
      expect(getLastProjectTab(7)).toBe('board')
    }
  })

  it('keeps the readable entries of a partly-corrupt map', () => {
    localStorage.setItem('mesa-last-project-tabs', '{"7":"files","9":{"x":1}}')
    expect(getLastProjectTab(7)).toBe('files')
    expect(getLastProjectTab(9)).toBe('board')
  })
})

describe('hrefs', () => {
  it('emits the bare project route for board, the tab segment otherwise', () => {
    expect(projectHref(7)).toBe('#/projects/7')
    rememberView('/projects/1/files')
    expect(projectHref(7)).toBe('#/projects/7')
    rememberView('/projects/7/files')
    expect(projectHref(7)).toBe('#/projects/7/files')
    rememberView('/projects/7/workflows/3')
    expect(projectHref(7)).toBe('#/projects/7/workflows')
  })
})

describe('plugin pages', () => {
  it('links to the bare page until a route was recorded, then to it', () => {
    expect(pluginHref('echo')).toBe('#/p/echo')
    rememberPluginView('echo', 'sessions/ab')
    expect(pluginHref('echo')).toBe('#/p/echo/sessions/ab')
    expect(pluginHref('other')).toBe('#/p/other')
    rememberPluginView('echo', '')
    expect(pluginHref('echo')).toBe('#/p/echo')
  })

  it('reads a corrupt map as nothing recorded', () => {
    for (const bad of ['', 'wat', '[]', '{"echo":5}']) {
      localStorage.setItem('naru-last-plugin-routes', bad)
      expect(pluginHref('echo')).toBe('#/p/echo')
    }
  })
})
