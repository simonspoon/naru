import { describe, expect, it } from 'vitest'
import {
  filterByKind,
  INBOX_KINDS,
  inboxKindClass,
  inboxKindLabel,
} from './inboxKind'

describe('INBOX_KINDS', () => {
  it('words exactly the four kinds', () => {
    expect(INBOX_KINDS.map((k) => k.kind)).toEqual([
      'change-request',
      'alert',
      'question',
      'external',
    ])
  })
})

describe('inboxKindLabel', () => {
  it('words each kind for the meta line', () => {
    expect(inboxKindLabel('change-request')).toBe('change request')
    expect(inboxKindLabel('alert')).toBe('alert')
    expect(inboxKindLabel('question')).toBe('question')
    expect(inboxKindLabel('external')).toBe('external')
  })
})

describe('inboxKindClass', () => {
  it('names one tint class per kind', () => {
    expect(inboxKindClass('change-request')).toBe('inbox-kind-change-request')
    expect(inboxKindClass('alert')).toBe('inbox-kind-alert')
    expect(inboxKindClass('question')).toBe('inbox-kind-question')
    expect(inboxKindClass('external')).toBe('inbox-kind-external')
  })
})

describe('filterByKind', () => {
  const items = [
    { id: 1, kind: 'alert' as const },
    { id: 2, kind: 'question' as const },
    { id: 3, kind: 'alert' as const },
  ]

  it('keeps everything, in order, for no kind', () => {
    expect(filterByKind(items, null).map((i) => i.id)).toEqual([1, 2, 3])
  })

  it('keeps only the chosen kind, in order', () => {
    expect(filterByKind(items, 'alert').map((i) => i.id)).toEqual([1, 3])
    expect(filterByKind(items, 'external')).toEqual([])
  })
})
