import { describe, expect, it } from 'vitest'
import { PANEL_IDS, PRESETS, pluginPanelId, revealPanel, type PluginPanelInfo } from './dockLayout'
import { filterPanels, panelsList, phoneRoute, phoneRows } from './panelsList'

const plugins: PluginPanelInfo[] = [
  { id: pluginPanelId('cc-dashboard'), label: 'Dashboard' },
  { id: pluginPanelId('other'), label: 'Other thing' },
]
const state = () => PRESETS.talk.make()
const ids = (g: ReturnType<typeof panelsList>) => g.flatMap((x) => x.rows.map((r) => r.id))

describe('panelsList (naru task 3172)', () => {
  it('lists every panel id but panels and main (naru task 3184), and each plugin panel, exactly once', () => {
    const all = ids(panelsList(state(), plugins))
    const skipped = ['panels', 'main']
    for (const id of PANEL_IDS) expect(all.filter((x) => x === id)).toHaveLength(skipped.includes(id) ? 0 : 1)
    for (const p of plugins) expect(all.filter((x) => x === p.id)).toHaveLength(1)
    expect(all).toHaveLength(PANEL_IDS.length - skipped.length + plugins.length)
  })

  it('groups Work, Agents, Knowledge, System, Plugins in order, with no Tasks row', () => {
    const g = panelsList(state(), plugins)
    expect(g.map((x) => x.name)).toEqual(['Work', 'Agents', 'Knowledge', 'System', 'Plugins'])
    expect(g[0].rows.map((r) => r.label)).toEqual(['Projects', 'Dashboard'])
    expect(g[4].rows.map((r) => r.label)).toEqual(['Other thing'])
  })

  it('omits an empty group', () => {
    expect(panelsList(state(), []).map((x) => x.name)).toEqual(['Work', 'Agents', 'Knowledge', 'System'])
  })
  it('lists Running Tasks under Agents and the System panel under System (naru task 3181)', () => {
    const g = panelsList(state(), [])
    const labels = (name: string) => g.find((x) => x.name === name)!.rows.map((r) => r.label)
    expect(labels('Agents')).toContain('Running Tasks')
    expect(labels('System')[0]).toBe('System')
    expect(g.flatMap((x) => x.rows).map((r) => r.label)).not.toContain('Agent watcher')
  })

  it('marks open panels and badges terminal instances, with no Inbox row (naru task 3185)', () => {
    const s = revealPanel(state(), 'mark')
    const row = (id: string) => panelsList(s, []).flatMap((g) => g.rows).find((r) => r.id === id)!
    expect(row('mark').open).toBe(true)
    expect(row('settings').open).toBe(false)
    expect(panelsList(s, []).flatMap((g) => g.rows).map((r) => r.label)).not.toContain('Inbox')
    expect(row('terminal').count).toBeUndefined()
  })
})

describe('filterPanels', () => {
  const groups = panelsList(state(), plugins)
  it('hides non-matching rows and empty groups, case-insensitively', () => {
    const f = filterPanels(groups, 'PROJ')
    expect(f).toHaveLength(1)
    expect(f[0].name).toBe('Work')
    expect(f[0].rows.map((r) => r.label)).toEqual(['Projects'])
  })
  it('an empty query restores everything and no match is empty', () => {
    expect(filterPanels(groups, '  ')).toEqual(groups)
    expect(filterPanels(groups, 'zzzz')).toEqual([])
  })
})

describe('plugin pages and the phone drawer (naru task 3173)', () => {
  const pages = [{ id: 'pageonly', label: 'Page only', href: '#/p/pageonly' }]
  const pluginHref = (id: string) => `#/p/${id}`
  it('lists a plugin page with no panel under Plugins, following its address', () => {
    const g = panelsList(state(), plugins, pages)
    const row = g.flatMap((x) => x.rows).find((r) => r.label === 'Page only')!
    expect(row.href).toBe('#/p/pageonly')
    expect(g.find((x) => x.name === 'Plugins')!.rows.map((r) => r.label)).toContain('Page only')
  })
  it('maps each phone row to its page and leaves out panels that have none', () => {
    const groups = phoneRows(panelsList(state(), plugins, pages), pluginHref)
    const rows = groups.flatMap((g) => g.rows)
    const route = (label: string) => phoneRoute(rows.find((r) => r.label === label)!, pluginHref)
    expect(route('Projects')).toBe('#/projects')
    expect(route('Settings')).toBe('#/settings')
    expect(route('Knowledge base')).toBe('#/kb')
    expect(route('Terminal')).toBe('#/terminal')
    expect(route('Running Tasks')).toBe('#/agent-watcher')
    expect(route('System')).toBe('#/system')
    expect(route('Dashboard')).toBe('#/p/cc-dashboard')
    expect(route('Page only')).toBe('#/p/pageonly')
    for (const none of ['Chat', 'Whiteboard', 'Mark', 'Mic', 'Audio', 'Inbox']) expect(rows.map((r) => r.label)).not.toContain(none)
  })
})
