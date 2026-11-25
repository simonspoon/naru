import { describe, expect, it } from 'vitest'
import {
  approvalPrompt,
  classifyRequest,
  dockPanelEntries,
  dotKind,
  errorReply,
  eventMessage,
  isHighImpact,
  navRows,
  okReply,
  parseFrameMessage,
  pollInterval,
  POLL_FAST_MS,
  POLL_SLOW_MS,
  reasonLine,
  retrySeconds,
  shellKind,
} from './plugins'
import type { PluginState } from './types/PluginState'
import type { PluginStatus } from './types/PluginStatus'

function plug(id: string, over: Partial<PluginStatus> = {}): PluginStatus {
  return {
    id,
    name: id,
    version: '1.0.0',
    status: 'running',
    pid: 1,
    retry_in_ms: null,
    last_error: null,
    approved: true,
    bundled: false,
    entry: ['/bin/p', '--x'],
    ui: {
      dir: 'ui',
      page: { title: `${id} page`, path: 'index.html', nav: true },
      panel: null,
      rpc_timeout_ms: 10000,
    },
    permissions: ['cc.read'],
    approved_permissions: ['cc.read'],
    new_permissions: [],
    ...over,
  }
}

describe('navRows', () => {
  it('lists only nav pages, in name order, titled by the page', () => {
    const list = [
      plug('zed', { name: 'Zed' }),
      plug('hidden', { ui: { dir: 'ui', page: { title: 'h', path: 'i.html', nav: false }, panel: null, rpc_timeout_ms: 1 } }),
      plug('none', { ui: null }),
      plug('alpha', { name: 'alpha' }),
    ]
    const rows = navRows(list)
    expect(rows.map((r) => r.id)).toEqual(['alpha', 'zed'])
    expect(rows[0]).toMatchObject({ label: 'alpha page', href: '#/p/alpha', dot: null, title: 'alpha' })
  })
  it('says whether the plugin has a dock panel for the row to open', () => {
    const withPanel = plug('a', {
      ui: { dir: 'ui', page: { title: 'A', path: 'i.html', nav: true }, panel: { title: 'A', path: 'i.html' }, rpc_timeout_ms: 1 },
    })
    expect(navRows([withPanel, plug('b')]).map((r) => r.panel)).toEqual([true, false])
  })
  it('carries a dot and a tooltip once not running', () => {
    const [r] = navRows([plug('a', { status: 'backoff' })])
    expect(r.dot).toBe('restarting')
    expect(r.title).toBe('a: restarting')
  })
  it('does not mutate its input', () => {
    const list = [plug('b'), plug('a')]
    navRows(list)
    expect(list.map((p) => p.id)).toEqual(['b', 'a'])
  })
})

describe('dotKind', () => {
  it('maps every state', () => {
    const want: Record<PluginState, ReturnType<typeof dotKind>> = {
      running: null,
      starting: 'restarting',
      backoff: 'restarting',
      needs_approval: 'approval',
      disabled: 'off',
      not_running: 'off',
      failed: 'error',
      invalid: 'error',
      incompatible: 'error',
      unavailable: 'error',
    }
    for (const [s, d] of Object.entries(want)) expect(dotKind(s as PluginState)).toBe(d)
  })
})

describe('dockPanelEntries', () => {
  it('is plugin:<id> titled by the panel, only with a panel', () => {
    const withPanel = plug('echo', { ui: { dir: 'ui', page: null, panel: { title: 'Echo', path: 'p.html' }, rpc_timeout_ms: 1 } })
    expect(dockPanelEntries([plug('x'), withPanel])).toEqual([{ id: 'plugin:echo', label: 'Echo' }])
  })
})

describe('shellKind', () => {
  const kind = (status: PluginState) => shellKind([plug('a', { status })], 'a', 'page')
  it('has no answer yet is loading, never not-found', () => {
    expect(shellKind(null, 'a', 'page')).toBe('loading')
  })
  it('an unknown id is not-found', () => {
    expect(shellKind([plug('a')], 'b', 'page')).toBe('not-found')
  })
  it('maps each status to its shell', () => {
    expect(kind('running')).toBe('frame')
    expect(kind('starting')).toBe('restarting')
    expect(kind('backoff')).toBe('restarting')
    expect(kind('failed')).toBe('failed')
    expect(kind('needs_approval')).toBe('approval')
    for (const s of ['disabled', 'invalid', 'incompatible', 'unavailable', 'not_running'] as const) {
      expect(kind(s)).toBe('reason')
    }
  })
  it('a running plugin without that surface is a reason line', () => {
    expect(shellKind([plug('a')], 'a', 'panel')).toBe('reason')
    expect(reasonLine(plug('a'), 'panel').headline).toBe('a has no panel.')
    expect(shellKind([plug('a')], 'a', 'embed')).toBe('frame')
  })
})

describe('reasonLine', () => {
  it('names the state and carries the manifest reason', () => {
    expect(reasonLine(plug('a', { name: 'Alpha', status: 'invalid', last_error: 'bad entry' }), 'page')).toEqual({
      headline: 'Alpha is invalid.',
      detail: 'bad entry',
    })
    expect(reasonLine(plug('a', { name: 'Alpha', status: 'disabled' }), 'page').headline).toBe('Alpha is disabled.')
  })
})

describe('approvalPrompt', () => {
  it('first install: name, id, version, entry joined, one line per permission', () => {
    const p = plug('echo', {
      name: 'Echo',
      status: 'needs_approval',
      approved: false,
      permissions: ['projects.read', 'tasks.write', 'pty.spawn'],
      approved_permissions: [],
      new_permissions: ['projects.read', 'tasks.write', 'pty.spawn'],
    })
    const a = approvalPrompt(p)
    expect(a).toMatchObject({ name: 'Echo', id: 'echo', version: '1.0.0', entry: '/bin/p --x', upgrade: false })
    expect(a.lines.map((l) => [l.permission, l.highImpact])).toEqual([
      ['projects.read', false],
      ['tasks.write', true],
      ['pty.spawn', true],
    ])
    expect(a.lines.every((l) => l.text.length > 0)).toBe(true)
    expect(a.intro).toBe('Echo asks to:')
  })
  it('an upgrade lists only the new permissions under "also wants"', () => {
    const a = approvalPrompt(
      plug('echo', {
        name: 'Echo',
        status: 'needs_approval',
        approved: false,
        permissions: ['cc.read', 'fs.project'],
        approved_permissions: ['cc.read'],
        new_permissions: ['fs.project'],
      }),
    )
    expect(a.upgrade).toBe(true)
    expect(a.intro).toBe('Echo also wants to:')
    expect(a.lines.map((l) => l.permission)).toEqual(['fs.project'])
  })
  it('high impact is the four named, every .write and anything unknown', () => {
    for (const p of ['pty.spawn', 'fs.project', 'agents.control', 'llm.run', 'kb.write', 'tasks.write', 'future.thing']) {
      expect(isHighImpact(p)).toBe(true)
    }
    for (const p of ['cc.read', 'projects.read', 'tasks.read', 'kb.read', 'agents.read']) expect(isHighImpact(p)).toBe(false)
  })
})

describe('pollInterval', () => {
  it('is slow with no answer, nothing shown or everything running', () => {
    expect(pollInterval(null, ['a'])).toBe(POLL_SLOW_MS)
    expect(pollInterval([], [])).toBe(POLL_SLOW_MS)
    expect(pollInterval([plug('a')], ['a'])).toBe(POLL_SLOW_MS)
  })
  it('is fast while a shown plugin is not running', () => {
    expect(pollInterval([plug('a', { status: 'needs_approval' })], ['a'])).toBe(POLL_FAST_MS)
    expect(pollInterval([plug('a', { status: 'failed' })], ['a'])).toBe(POLL_FAST_MS)
  })
  it('stays slow for a stopped plugin nobody is looking at', () => {
    expect(pollInterval([plug('a', { status: 'disabled' })], [])).toBe(POLL_SLOW_MS)
  })
  it('is fast for a plugin mid-start even when not shown', () => {
    expect(pollInterval([plug('a', { status: 'starting' })], [])).toBe(POLL_FAST_MS)
  })
})

describe('retrySeconds', () => {
  it('counts down and stops at zero', () => {
    expect(retrySeconds(4000, 0)).toBe(4)
    expect(retrySeconds(4000, 1500)).toBe(3)
    expect(retrySeconds(4000, 9000)).toBe(0)
  })
})

describe('parseFrameMessage', () => {
  const ok = { naru: 2, k: 'key', id: 1, method: 'cc.dashboard', params: { a: 1 } }
  it('accepts the doc shape', () => {
    expect(parseFrameMessage(ok, 'key')).toEqual({ id: 1, method: 'cc.dashboard', params: { a: 1 } })
    expect(parseFrameMessage({ ...ok, id: 'x', params: undefined }, 'key')).toEqual({ id: 'x', method: 'cc.dashboard', params: undefined })
  })
  it('refuses a wrong version, key or shape', () => {
    expect(parseFrameMessage({ ...ok, naru: 1 }, 'key')).toBeNull()
    expect(parseFrameMessage({ ...ok, naru: '2' }, 'key')).toBeNull()
    expect(parseFrameMessage({ ...ok, k: 'other' }, 'key')).toBeNull()
    expect(parseFrameMessage({ ...ok, k: undefined }, 'key')).toBeNull()
    expect(parseFrameMessage({ ...ok, id: null }, 'key')).toBeNull()
    expect(parseFrameMessage({ ...ok, id: NaN }, 'key')).toBeNull()
    expect(parseFrameMessage({ ...ok, id: {} }, 'key')).toBeNull()
    expect(parseFrameMessage({ ...ok, method: '' }, 'key')).toBeNull()
    expect(parseFrameMessage({ ...ok, method: 5 }, 'key')).toBeNull()
    expect(parseFrameMessage({ ...ok, method: 'x'.repeat(201) }, 'key')).toBeNull()
    expect(parseFrameMessage({ naru: 2, id: 1, result: 1 }, 'key')).toBeNull()
    expect(parseFrameMessage(null, 'key')).toBeNull()
    expect(parseFrameMessage('naru', 'key')).toBeNull()
  })
  it('never mistakes a custom panel (naru: 1) or a board message', () => {
    expect(parseFrameMessage({ naru: 1, k: 'key', id: 1, method: 'm' }, 'key')).toBeNull()
    expect(parseFrameMessage({ naru: 'board-theme', vars: {} }, 'key')).toBeNull()
  })
})

describe('classifyRequest', () => {
  const req = (method: string, params?: unknown) => ({ id: 1, method, params })
  it('forwards anything outside the naru. namespace', () => {
    expect(classifyRequest(req('cc.dashboard'))).toEqual({ do: 'rpc' })
    expect(classifyRequest(req('setRoute'))).toEqual({ do: 'rpc' })
  })
  it('hello', () => {
    expect(classifyRequest(req('naru.hello'))).toEqual({ do: 'hello' })
  })
  it('setRoute needs a string route', () => {
    expect(classifyRequest(req('naru.setRoute', { route: 'a/b' }))).toEqual({ do: 'setRoute', route: 'a/b' })
    expect(classifyRequest(req('naru.setRoute', { route: '' }))).toEqual({ do: 'setRoute', route: '' })
    expect(classifyRequest(req('naru.setRoute', { route: 1 }))).toMatchObject({ do: 'error', code: 'usage' })
    expect(classifyRequest(req('naru.setRoute'))).toMatchObject({ do: 'error', code: 'usage' })
    expect(classifyRequest(req('naru.setRoute', { route: 'x'.repeat(2000) }))).toMatchObject({ do: 'error' })
  })
  it('navigate accepts only a #/ string', () => {
    expect(classifyRequest(req('naru.navigate', { hash: '#/projects/1' }))).toEqual({ do: 'navigate', hash: '#/projects/1' })
    for (const hash of ['https://evil.example', 'javascript:alert(1)', '/projects', '#', '#x', 3, undefined]) {
      expect(classifyRequest(req('naru.navigate', { hash }))).toMatchObject({ do: 'error', code: 'usage' })
    }
  })
  it('setContext takes optional strings, clamped', () => {
    expect(classifyRequest(req('naru.setContext', { label: 'L' }))).toEqual({ do: 'setContext', label: 'L', detail: null })
    expect(classifyRequest(req('naru.setContext', {}))).toEqual({ do: 'setContext', label: null, detail: null })
    expect(classifyRequest(req('naru.setContext', { label: 4 }))).toMatchObject({ do: 'error' })
    const long = classifyRequest(req('naru.setContext', { detail: 'd'.repeat(500) }))
    expect(long).toMatchObject({ do: 'setContext' })
    expect((long as { detail: string }).detail).toHaveLength(200)
  })
  it('an unknown naru. method is a usage error, never forwarded', () => {
    expect(classifyRequest(req('naru.exec'))).toMatchObject({ do: 'error', code: 'usage' })
  })
})

describe('message builders', () => {
  it('match the protocol shapes', () => {
    expect(okReply(3, { a: 1 })).toEqual({ naru: 2, id: 3, result: { a: 1 } })
    expect(errorReply('x', 'unavailable', 'down')).toEqual({ naru: 2, id: 'x', error: { code: 'unavailable', message: 'down' } })
    expect(eventMessage('route', { route: 'a' })).toEqual({ naru: 2, event: 'route', data: { route: 'a' } })
  })
})
