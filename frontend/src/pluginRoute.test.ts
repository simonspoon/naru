import { describe, expect, it } from 'vitest'
import { decodeRoute, encodeRoute, parsePluginRoute, pluginFrameSrc, pluginHash } from './pluginRoute'

describe('parsePluginRoute', () => {
  it('reads the id and an empty rest', () => {
    expect(parsePluginRoute('/p/cc-dashboard')).toEqual({ id: 'cc-dashboard', rest: '' })
  })
  it('keeps the rest verbatim, slashes and all', () => {
    expect(parsePluginRoute('/p/echo/sessions/ab/timeline')).toEqual({ id: 'echo', rest: 'sessions/ab/timeline' })
    expect(parsePluginRoute('/p/echo/')).toEqual({ id: 'echo', rest: '' })
  })
  it('refuses anything that is not a plugin route', () => {
    for (const p of ['/', '/projects/1', '/p', '/p/', '/p/A', '/p/1x', '/p/x', '/px/echo', '/cc/p/echo']) {
      expect(parsePluginRoute(p)).toBeNull()
    }
  })
})

describe('pluginHash', () => {
  it('builds the page address', () => {
    expect(pluginHash('echo')).toBe('#/p/echo')
    expect(pluginHash('echo', 'a/b')).toBe('#/p/echo/a/b')
  })
  it('drops leading slashes so one address has one spelling', () => {
    expect(pluginHash('echo', '/a')).toBe('#/p/echo/a')
    expect(pluginHash('echo', '/')).toBe('#/p/echo')
  })
  it('round-trips through the parser', () => {
    const h = pluginHash('echo', 'x/y')
    expect(parsePluginRoute(h.slice(1))).toEqual({ id: 'echo', rest: 'x/y' })
  })
})

describe('pluginFrameSrc', () => {
  it('serves under /plugins/<id>/ui with the key in the fragment', () => {
    expect(pluginFrameSrc('echo', 'index.html', 'abc')).toBe('/plugins/echo/ui/index.html#k=abc')
  })
  it('encodes each segment and ignores stray slashes', () => {
    expect(pluginFrameSrc('echo', '/a b/c#d.html', 'k')).toBe('/plugins/echo/ui/a%20b/c%23d.html#k=k')
  })
})

describe('route encoding', () => {
  it('a space and a percent survive a round trip through the hash', () => {
    for (const route of ['a b', '50%', 'a b/100%/c#d?e', 'x//y', 'tail/']) {
      const hash = pluginHash('echo', route)
      expect(hash).not.toMatch(/ /)
      const parsed = parsePluginRoute(hash.slice(1))!
      expect(decodeRoute(parsed.rest)).toBe(route)
    }
  })
  it('builds the encoded hash and decodes what the router read', () => {
    expect(pluginHash('echo', 'a b/50%')).toBe('#/p/echo/a%20b/50%25')
    expect(encodeRoute('/a b')).toBe('a%20b')
    expect(decodeRoute('a%20b/50%25')).toBe('a b/50%')
  })
  it('keeps a segment that is not valid percent-encoding as written', () => {
    expect(decodeRoute('a%zz/b%20c')).toBe('a%zz/b c')
  })
})
