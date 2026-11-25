import { describe, expect, it } from 'vitest'
import {
  appHash,
  backTarget,
  parseRoute,
  projectRoute,
  sessionRoute,
  tabRoute,
  timelineRoute,
} from './route'
import { decodeRoute } from '../../pluginRoute'

describe('parseRoute', () => {
  it('maps the tabs', () => {
    expect(parseRoute('')).toEqual({ page: 'tab', tab: 'overview' })
    expect(parseRoute('/')).toEqual({ page: 'tab', tab: 'overview' })
    expect(parseRoute('skills-agents')).toEqual({ page: 'tab', tab: 'skills-agents' })
    expect(parseRoute('projects')).toEqual({ page: 'tab', tab: 'projects' })
    expect(parseRoute('sessions')).toEqual({ page: 'tab', tab: 'sessions' })
  })

  it('maps the project-scoped dashboard', () => {
    expect(parseRoute('projects/7')).toEqual({ page: 'project', projectId: 7 })
    expect(parseRoute('projects/0')).toEqual({ page: 'tab', tab: 'overview' })
    expect(parseRoute('projects/x')).toEqual({ page: 'tab', tab: 'overview' })
  })

  it('maps a session and its timeline, carrying the origin', () => {
    expect(parseRoute('sessions/abc')).toEqual({ page: 'session', sessionId: 'abc', origin: null })
    expect(parseRoute('sessions/abc?project=3')).toEqual({
      page: 'session',
      sessionId: 'abc',
      origin: 3,
    })
    expect(parseRoute('sessions/abc/timeline?project=3')).toEqual({
      page: 'timeline',
      sessionId: 'abc',
      origin: 3,
    })
    expect(parseRoute('sessions/abc/graph')).toEqual({
      page: 'timeline',
      sessionId: 'abc',
      origin: null,
    })
  })

  it('degrades a bad origin and an unknown route', () => {
    expect(parseRoute('sessions/abc?project=-1')).toEqual({
      page: 'session',
      sessionId: 'abc',
      origin: null,
    })
    expect(parseRoute('nope')).toEqual({ page: 'tab', tab: 'overview' })
    expect(parseRoute('sessions/a/b/c')).toEqual({ page: 'tab', tab: 'overview' })
  })
})

describe('formatters round-trip', () => {
  it('parse(format(x)) is x', () => {
    expect(parseRoute(sessionRoute('s1', 4))).toEqual({ page: 'session', sessionId: 's1', origin: 4 })
    expect(parseRoute(timelineRoute('s1', null))).toEqual({
      page: 'timeline',
      sessionId: 's1',
      origin: null,
    })
    expect(parseRoute(projectRoute(9))).toEqual({ page: 'project', projectId: 9 })
    expect(parseRoute(tabRoute('overview'))).toEqual({ page: 'tab', tab: 'overview' })
    expect(parseRoute(tabRoute('projects'))).toEqual({ page: 'tab', tab: 'projects' })
  })

  it('round-trips an id with ?, # and / through the app address', () => {
    const id = 'a/b?c#d'
    for (const origin of [null, 4]) {
      const hash = appHash(sessionRoute(id, origin))
      // the app: strip `#/p/cc-dashboard/`, then decodeRoute
      const rest = decodeRoute(hash.slice('#/p/cc-dashboard/'.length))
      expect(parseRoute(rest)).toEqual({ page: 'session', sessionId: id, origin })
      const t = decodeRoute(appHash(timelineRoute(id, origin)).slice('#/p/cc-dashboard/'.length))
      expect(parseRoute(t)).toEqual({ page: 'timeline', sessionId: id, origin })
    }
  })

  it('encodes the origin in the app address and parses it back decoded', () => {
    expect(appHash(sessionRoute('s1', 4))).toBe('#/p/cc-dashboard/sessions/s1%3Fproject%3D4')
    expect(appHash('')).toBe('#/p/cc-dashboard')
  })
})

describe('backTarget', () => {
  it('goes to the Sessions tab, or the app project dashboard', () => {
    expect(backTarget(null)).toEqual({ route: 'sessions' })
    expect(backTarget(5)).toEqual({ app: '#/projects/5/dashboard' })
  })
})
