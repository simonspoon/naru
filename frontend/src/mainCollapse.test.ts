import { beforeEach, describe, expect, it } from 'vitest'
import { loadMainCollapsed, mainFloor, saveMainCollapsed } from './mainCollapse'

beforeEach(() => {
  localStorage.clear()
})

describe('loadMainCollapsed / saveMainCollapsed', () => {
  it('is expanded on a first visit', () => {
    expect(loadMainCollapsed()).toBe(false)
  })

  it('round-trips both states', () => {
    saveMainCollapsed(true)
    expect(loadMainCollapsed()).toBe(true)
    saveMainCollapsed(false)
    expect(loadMainCollapsed()).toBe(false)
    expect(localStorage.getItem('mesa-main-collapsed')).toBeNull()
  })

  it('reads anything but "1" as expanded', () => {
    for (const raw of ['true', '0', '', 'null']) {
      localStorage.setItem('mesa-main-collapsed', raw)
      expect(loadMainCollapsed()).toBe(false)
    }
  })
})

describe('mainFloor', () => {
  it('is the floor while expanded and zero while folded', () => {
    expect(mainFloor(false, 320)).toBe(320)
    expect(mainFloor(true, 320)).toBe(0)
  })
})
