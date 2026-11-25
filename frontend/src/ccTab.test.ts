import { describe, expect, it } from 'vitest'
import { CC_TABS, ccTabLabel } from './ccTab'

describe('strip', () => {
  it('lists the four tabs in order, overview first', () => {
    expect(CC_TABS).toEqual(['overview', 'skills-agents', 'projects', 'sessions'])
  })

  it('labels each tab', () => {
    expect(CC_TABS.map(ccTabLabel)).toEqual([
      'Overview',
      'Skills & Agents',
      'Projects',
      'Sessions',
    ])
  })
})
