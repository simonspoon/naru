import { describe, expect, it } from 'vitest'
import { AUTO, assignableProjects, assignmentValue, parseAssignmentValue } from './ccAssign'
import type { Project } from './types/Project'

const proj = (id: number, name: string, local_path: string | null, archived = false) =>
  ({ id, name, local_path, archived }) as Project

describe('assignment select values', () => {
  it('round-trips a project id and maps none to auto', () => {
    expect(assignmentValue(null)).toBe(AUTO)
    expect(assignmentValue(71)).toBe('71')
    expect(parseAssignmentValue('71')).toBe(71)
    expect(parseAssignmentValue(AUTO)).toBeNull()
    expect(parseAssignmentValue('junk')).toBeNull()
  })
})

describe('assignableProjects', () => {
  const all = [
    proj(2, 'zeta', '/z'),
    proj(1, 'alpha', '/a'),
    proj(3, 'pathless', null),
    proj(4, 'old', '/o', true),
  ]

  it('offers path-bearing, unarchived projects by name', () => {
    expect(assignableProjects(all, null).map((p) => p.id)).toEqual([1, 2])
  })

  it('keeps the currently assigned project even when it is not assignable', () => {
    expect(assignableProjects(all, 3).map((p) => p.id)).toEqual([1, 3, 2])
    expect(assignableProjects(all, 4).map((p) => p.id)).toEqual([1, 4, 2])
  })
})
