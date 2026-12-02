import { describe, expect, it } from 'vitest'
import { PANEL_IDS, PRESETS, pluginPanelId, revealPanel, type PluginPanelInfo } from './dockLayout'
import { filterPanels, panelsList } from './panelsList'

const plugins: PluginPanelInfo[] = [
  { id: pluginPanelId('cc-dashboard'), label: 'Dashboard' },
  { id: pluginPanelId('other'), label: 'Other thing' },
]
const state = () => PRESETS.talk.make()
const ids = (g: ReturnType<typeof panelsList>) => g.flatMap((x) => x.rows.map((r) => r.id))

describe('panelsList (naru task 3172)', () => {
  it('lists every panel id but panels itself, and each plugin panel, exactly once', () => {
    const all = ids(panelsList(state(), false, plugins, 0))
    for (const id of PANEL_IDS) expect(all.filter((x) => x === id)).toHaveLength(id === 'panels' ? 0 : 1)
    for (const p of plugins) expect(all.filter((x) => x === p.id)).toHaveLength(1)
    expect(all).toHaveLength(PANEL_IDS.length - 1 + plugins.length)
  })

  it('groups Work, Agents, Knowledge, System, Plugins in order, with Tasks for main', () => {
    const g = panelsList(state(), false, plugins, 0)
    expect(g.map((x) => x.name)).toEqual(['Work', 'Agents', 'Knowledge', 'System', 'Plugins'])
    expect(g[0].rows.map((r) => r.label)).toEqual(['Inbox', 'Projects', 'Tasks', 'Dashboard'])
    expect(g[4].rows.map((r) => r.label)).toEqual(['Other thing'])
  })

  it('omits an empty group', () => {
    expect(panelsList(state(), false, [], 0).map((x) => x.name)).toEqual(['Work', 'Agents', 'Knowledge', 'System'])
  })

  it('marks open panels and badges inbox unread and terminal instances', () => {
    const s = revealPanel(state(), 'mark')
    const row = (id: string) => panelsList(s, false, [], 3).flatMap((g) => g.rows).find((r) => r.id === id)!
    expect(row('mark').open).toBe(true)
    expect(row('settings').open).toBe(false)
    expect(row('inbox').count).toBe(3)
    expect(row('terminal').count).toBeUndefined()
  })
})

describe('filterPanels', () => {
  const groups = panelsList(state(), false, plugins, 0)
  it('hides non-matching rows and empty groups, case-insensitively', () => {
    const f = filterPanels(groups, 'INB')
    expect(f).toHaveLength(1)
    expect(f[0].name).toBe('Work')
    expect(f[0].rows.map((r) => r.label)).toEqual(['Inbox'])
  })
  it('an empty query restores everything and no match is empty', () => {
    expect(filterPanels(groups, '  ')).toEqual(groups)
    expect(filterPanels(groups, 'zzzz')).toEqual([])
  })
})
