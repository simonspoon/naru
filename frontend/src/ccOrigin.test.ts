import { describe, expect, it } from 'vitest'
import { ccBackLabel, ccOriginFromHash, splitHashQuery } from './ccOrigin'

describe('splitHashQuery', () => {
  it('returns a query-less path unchanged', () => {
    expect(splitHashQuery('/cc/sessions/abc')).toEqual({ path: '/cc/sessions/abc', query: '' })
  })

  it('splits the query off the path', () => {
    expect(splitHashQuery('/cc/sessions/abc?project=3')).toEqual({
      path: '/cc/sessions/abc',
      query: 'project=3',
    })
  })

  it('keeps the whole query when it holds more than one key', () => {
    expect(splitHashQuery('/cc/sessions/abc/timeline?project=3&x=1').query).toBe('project=3&x=1')
  })
})

describe('ccOriginFromHash', () => {
  it('reads the project id out of the query', () => {
    expect(ccOriginFromHash('/cc/sessions/abc?project=3')).toBe(3)
    expect(ccOriginFromHash('/cc/sessions/abc/timeline?project=12')).toBe(12)
  })

  it('is null for a path carrying no query', () => {
    expect(ccOriginFromHash('/cc/sessions/abc')).toBeNull()
  })

  it('degrades to no origin for a malformed value rather than throwing', () => {
    for (const hash of [
      '/cc/sessions/abc?project=',
      '/cc/sessions/abc?project=nope',
      '/cc/sessions/abc?project=-3',
      '/cc/sessions/abc?project=0',
      '/cc/sessions/abc?project=3.5',
      '/cc/sessions/abc?other=3',
      '/cc/sessions/abc?',
    ]) {
      expect(ccOriginFromHash(hash)).toBeNull()
    }
  })
})

describe('ccBackLabel', () => {
  it('labels the way back to the global Sessions table with no origin', () => {
    expect(ccBackLabel(null, 'mesa')).toBe('← Sessions')
  })

  it('labels the project dashboard it came from', () => {
    expect(ccBackLabel(3, 'mesa')).toBe('← mesa dashboard')
  })

  it('labels the project dashboard without a name until the detail lands', () => {
    expect(ccBackLabel(3, null)).toBe('← Dashboard')
  })
})
