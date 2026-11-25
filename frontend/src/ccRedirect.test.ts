import { describe, expect, it } from 'vitest'
import { ccRedirectHash, landingHash } from './ccRedirect'
import { appHash, sessionRoute, timelineRoute } from './plugins/cc-dashboard/route'
import type { PluginStatus } from './types/PluginStatus'

const plug = (status: string, id = 'cc-dashboard') => ({ id, status }) as unknown as PluginStatus

describe('ccRedirectHash', () => {
  it('maps the retired addresses', () => {
    expect(ccRedirectHash('/cc')).toBe('#/p/cc-dashboard')
    expect(ccRedirectHash('/cc/sessions')).toBe('#/p/cc-dashboard/sessions')
    expect(ccRedirectHash('/cc/skills-agents')).toBe('#/p/cc-dashboard/skills-agents')
    expect(ccRedirectHash('/cc/projects')).toBe('#/p/cc-dashboard/projects')
    expect(ccRedirectHash('/cc/sessions/abc')).toBe('#/p/cc-dashboard/sessions/abc')
    expect(ccRedirectHash('/cc/sessions/abc/timeline')).toBe('#/p/cc-dashboard/sessions/abc/timeline')
    expect(ccRedirectHash('/cc/sessions/abc/graph')).toBe('#/p/cc-dashboard/sessions/abc/timeline')
  })
  it('carries the project origin, encoded as the plugin does', () => {
    expect(ccRedirectHash('/cc/sessions/abc?project=7')).toBe(appHash('sessions/abc?project=7'))
    expect(ccRedirectHash('/cc/sessions/abc/graph?project=7')).toBe(appHash('sessions/abc/timeline?project=7'))
    expect(ccRedirectHash('/cc/sessions/abc?project=x')).toBe('#/p/cc-dashboard/sessions/abc')
  })
  it('re-encodes the session id once', () => {
    expect(ccRedirectHash('/cc/sessions/a%20b')).toBe(appHash('sessions/a%20b'))
    expect(ccRedirectHash('/cc/sessions/a%2Fb%3Fc%23d')).toBe(appHash(sessionRoute('a/b?c#d', null)))
    expect(ccRedirectHash('/cc/sessions/a%2Fb%3Fc%23d/graph?project=2')).toBe(
      appHash(timelineRoute('a/b?c#d', 2)),
    )
  })
  it('leaves other addresses alone', () => {
    expect(ccRedirectHash('/')).toBeNull()
    expect(ccRedirectHash('/projects/3/dashboard')).toBeNull()
    expect(ccRedirectHash('/ccx')).toBeNull()
  })
  it('sends an unknown /cc path to the overview', () => {
    expect(ccRedirectHash('/cc/nope')).toBe('#/p/cc-dashboard')
  })
})

describe('landingHash', () => {
  it('waits for the list', () => {
    expect(landingHash(null)).toBeNull()
  })
  it('goes to the plugin when it runs or starts', () => {
    expect(landingHash([plug('running')])).toBe('#/p/cc-dashboard')
    expect(landingHash([plug('starting')])).toBe('#/p/cc-dashboard')
  })
  it('goes to the projects otherwise', () => {
    for (const s of ['disabled', 'backoff', 'failed', 'needs_approval', 'unavailable']) {
      expect(landingHash([plug(s)])).toBe('#/projects')
    }
    expect(landingHash([])).toBe('#/projects')
    expect(landingHash([plug('running', 'other')])).toBe('#/projects')
  })
})
