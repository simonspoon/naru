import { describe, expect, it } from 'vitest'
import { parseShellIds, serializeShellIds } from './terminalShells'

const ID = '0a1b2c3d-1111-2222-3333-444455556666'

describe('terminal shell id persistence', () => {
  it('round-trips a scope -> shell id map', () => {
    const ids = new Map([
      ['global', ID],
      ['project:7', 'abc_DEF-1'],
      ['instance:terminal:2', 'zzz'],
    ])
    expect(parseShellIds(serializeShellIds(ids))).toEqual(ids)
  })

  it('reads nothing as an empty map', () => {
    expect(parseShellIds(null).size).toBe(0)
    expect(parseShellIds('').size).toBe(0)
  })

  it('survives garbage without throwing', () => {
    expect(parseShellIds('{not json').size).toBe(0)
    expect(parseShellIds('[1,2]').size).toBe(0)
    expect(parseShellIds('"x"').size).toBe(0)
    expect(parseShellIds('null').size).toBe(0)
  })

  it('drops ids the server would refuse', () => {
    const raw = JSON.stringify({ ok: ID, num: 5, slash: 'a/b', empty: '', long: 'x'.repeat(65) })
    expect([...parseShellIds(raw).keys()]).toEqual(['ok'])
  })
})
