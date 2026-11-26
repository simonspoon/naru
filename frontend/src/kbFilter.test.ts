import { describe, expect, it } from 'vitest'
import { isKbPath, kbLinkTarget, kbNoteHref, kbPathFromRoute } from './kbFilter'

describe('kbFilter', () => {
  it('round-trips a note path through the route', () => {
    const href = kbNoteHref('topics/a b/x.md')
    expect(href).toBe('#/kb/topics/a%20b/x.md')
    expect(kbPathFromRoute(href.slice(1))).toBe('topics/a b/x.md')
    expect(kbPathFromRoute('/kb')).toBeNull()
    expect(kbPathFromRoute('/kb/%E0%A4%A')).toBeNull()
  })
})

describe('kb panel links (naru task 3037)', () => {
  it('knows a knowledge base address', () => {
    expect(isKbPath('/kb')).toBe(true)
    expect(isKbPath('/kb/topics/a.md')).toBe(true)
    expect(isKbPath('/kb/')).toBe(false)
    expect(isKbPath('/kbx')).toBe(false)
    expect(isKbPath('/projects/2')).toBe(false)
  })
  it('opens notes, sources and the back link in place', () => {
    expect(kbLinkTarget(kbNoteHref('topics/a b/x.md'))).toEqual({ note: 'topics/a b/x.md' })
    expect(kbLinkTarget('#/kb')).toEqual({ note: null })
  })
  it('lets links that leave the knowledge base navigate', () => {
    expect(kbLinkTarget('#/p/cc-dashboard/sessions/abc')).toBeNull()
    expect(kbLinkTarget('https://example.com/kb')).toBeNull()
    expect(kbLinkTarget(null)).toBeNull()
    expect(kbLinkTarget(undefined)).toBeNull()
  })
})
