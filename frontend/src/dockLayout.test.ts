import { describe, expect, it, vi } from 'vitest'
import { collectLeafIds, type PaneNode } from './lib/paneTree'
import {
  activateTab,
  agentPanelId,
  applyPluginPanels,
  applyPluginPanelsToStore,
  isPluginPanelId,
  pluginPanelId,
  pluginPanels,
  type PluginPanelInfo,
  agentPanels,
  customPanelId,
  customPanels,
  isCustomPanelId,
  isDockPanelId,
  isInstancePanelId,
  isPanelId,
  newInstancePanels,
  nextInstanceId,
  panelInstances,
  openCustomPanel,
  openAgentPanel,
  panelLabel,
  panelVerb,
  closePanel,
  closedPanels,
  debouncedSaver,
  defaultStore,
  deleteLayout,
  missingBuiltins,
  moveLayout,
  renameLayout,
  restoreDefaultLayouts,
  dropPanel,
  groupOf,
  isVisible,
  panelEntries,
  PANEL_IDS,
  parseState,
  parseStore,
  PRESETS,
  resetLayout,
  revealPanel,
  saveAs,
  selectLayout,
  serializeStore,
  setRatios,
  updateActive,
  applyProjectNames,
  openProjectPanel,
  panelFullLabel,
  projectPanelId,
  projectPanels,
  isProjectPanelId,
  isWorkflowPanelId,
  openWorkflowPanel,
  workflowPanelId,
  workflowPanels,
  dockToCenter,
  dockToZone,
  foldAll,
  setZoneSize,
  fitZones,
  zoneMaxSize,
  CENTER_MIN_WIDTH,
  CENTER_MIN_HEIGHT,
  toggleZone,
  zoneIconClick,
  zoneOf,
  zoneOfGroup,
  zoneOpen,
  zonePanels,
  zoneState,
  zoneTree,
  ZONE_IDS,
  type DockState,
} from './dockLayout'

const talk = () => PRESETS.talk.make()

function docked(s: DockState): string[] {
  return PANEL_IDS.filter((p) => groupOf(s, p) !== null)
}

function consistent(s: DockState) {
  // Every leaf of the centre's or a zone's tree (naru task 3132) has a group
  // and every group exactly one leaf, in the tree its id names; each panel at
  // most once.
  const centre = collectLeafIds(s.tree)
  for (const g of centre) expect(zoneOfGroup(g)).toBeNull()
  const zoned = ZONE_IDS.flatMap((z) => collectLeafIds(zoneTree(s, z)).map((g) => (expect(zoneOfGroup(g)).toBe(z), g)))
  const leaves = [...centre, ...zoned].sort()
  expect(Object.keys(s.groups).sort()).toEqual(leaves)
  const tabs = Object.values(s.groups).flatMap((g) => g.tabs)
  expect(new Set(tabs).size).toBe(tabs.length)
  for (const g of Object.values(s.groups)) expect(g.tabs).toContain(g.active)
}

describe('presets', () => {
  it('are consistent and keep workflows closed', () => {
    for (const p of Object.values(PRESETS)) {
      const s = p.make()
      consistent(s)
      expect(groupOf(s, 'workflows')).toBeNull()
      expect(groupOf(s, 'watcher')).toBeNull()
      expect(groupOf(s, 'audio')).toBeNull()
      expect(groupOf(s, 'ambient')).toBeNull()
      expect(groupOf(s, 'kb')).toBeNull()
      expect(groupOf(s, 'library')).toBeNull()
      expect(groupOf(s, 'settings')).toBeNull()
      expect(groupOf(s, 'mic')).toBeNull()
      expect(groupOf(s, 'main')).not.toBeNull()
    }
  })
  it('talk stacks agents and terminal, agents in front', () => {
    const s = talk()
    expect(groupOf(s, 'agents')).toBe(groupOf(s, 'terminal'))
    expect(isVisible(s, 'agents')).toBe(true)
    expect(isVisible(s, 'terminal')).toBe(false)
  })
})

describe('panel verbs', () => {
  it('has no Inbox panel and no #/inbox verbs (naru task 3185)', () => {
    expect(PANEL_IDS as readonly string[]).not.toContain('inbox')
    expect(panelEntries(talk()).map((e) => e.label)).not.toContain('Inbox')
    expect(panelVerb('/inbox')).toBeNull()
    expect(panelVerb('/inbox/read')).toBeNull()
    expect(panelVerb('/inbox/archived')).toBeNull()
  })
  it('keeps the older verbs and leaves pages alone', () => {
    expect(panelVerb('/terminal')).toBe('terminal')
    expect(panelVerb('/agent-watcher')).toBe('watcher')
    expect(panelVerb('/projects')).toBe('projects')
    expect(panelVerb('/projects/2')).toBeNull()
    expect(panelVerb('/toString')).toBeNull()
  })
})

describe('mic panel (naru task 3078)', () => {
  it('is a built-in panel titled Mic, closed in the panels menu', () => {
    expect(PANEL_IDS).toContain('mic')
    expect(panelLabel('mic')).toBe('Mic')
    expect(panelEntries(PRESETS.talk.make()).find((e) => e.id === 'mic')).toMatchObject({ label: 'Mic', where: 'closed' })
  })
  it('first opens directly above Chat in every split preset', () => {
    // Dock keeps Chat in the bottom zone, where Mic joins it (edge zones below).
    for (const p of Object.values(PRESETS).filter((x) => x !== PRESETS.dock)) {
      const s = revealPanel(p.make(), 'mic')
      consistent(s)
      const mic = groupOf(s, 'mic')
      expect(mic).not.toBeNull()
      expect(mic).not.toBe(groupOf(s, 'chat'))
      // Mic sits directly above Chat in one column split.
      const chat = groupOf(s, 'chat')
      const pairs: string[][] = []
      const walk = (n: PaneNode<'group'>): void => {
        if (n.kind !== 'split') return
        if (n.orientation === 'column') pairs.push(n.children.map((c) => (c.node.kind === 'leaf' ? c.node.id : '')))
        n.children.forEach((c) => walk(c.node))
      }
      walk(s.tree)
      expect(pairs.some((ids) => ids.indexOf(chat!) > 0 && ids[ids.indexOf(chat!) - 1] === mic)).toBe(true)
    }
  })
  it('keeps its first spot through a save and load', () => {
    const s = parseState(JSON.parse(JSON.stringify(PRESETS.talk.make())))
    expect(s?.lastSpot.mic).toEqual({ anchor: 'chat', edge: 'top' })
  })
})

// A layout saved before the left zone held Mark and Panels (naru task 3173).
function withoutLeftZone(state: DockState): DockState {
  const raw = JSON.parse(JSON.stringify(state))
  for (const g of Object.keys(raw.groups)) if (g.startsWith('zone:left')) delete raw.groups[g]
  delete raw.zoneTrees.left
  delete raw.zones.left
  return parseState(raw)!
}

describe('mark panel (naru task 3171)', () => {
  it('is a built-in panel titled Mark, docked in the left zone of every preset', () => {
    expect(PANEL_IDS).toContain('mark')
    expect(isPanelId('mark')).toBe(true)
    expect(panelLabel('mark')).toBe('Mark')
    expect(panelEntries(PRESETS.talk.make()).find((e) => e.id === 'mark')).toMatchObject({ label: 'Mark', where: 'dock' })
    for (const p of Object.values(PRESETS)) expect(zoneOf(p.make(), 'mark')).toBe('left')
  })
  it('opens somewhere consistent when revealed', () => {
    for (const p of Object.values(PRESETS)) {
      const s = revealPanel(withoutLeftZone(p.make()), 'mark')
      consistent(s)
      expect(groupOf(s, 'mark')).not.toBeNull()
    }
  })
  it('a saved layout from before has no Mark panel', () => {
    const s = withoutLeftZone(PRESETS.talk.make())
    expect(groupOf(s, 'mark')).toBeNull()
  })
})

describe('panels panel (naru task 3172)', () => {
  it('is a built-in panel titled Panels, docked in the left zone of every preset', () => {
    expect(PANEL_IDS).toContain('panels')
    expect(isPanelId('panels')).toBe(true)
    expect(panelLabel('panels')).toBe('Panels')
    for (const p of Object.values(PRESETS)) expect(zoneOf(p.make(), 'panels')).toBe('left')
  })
  it('opens somewhere consistent when revealed, and a saved layout from before loads without it', () => {
    for (const p of Object.values(PRESETS)) {
      const s = revealPanel(withoutLeftZone(p.make()), 'panels')
      consistent(s)
      expect(groupOf(s, 'panels')).not.toBeNull()
    }
    expect(groupOf(withoutLeftZone(PRESETS.talk.make()), 'panels')).toBeNull()
  })
})

describe('Running Tasks and System panels (naru task 3181)', () => {
  it('titles the watcher Running Tasks, and a saved layout holding it still loads it', () => {
    expect(panelLabel('watcher')).toBe('Running Tasks')
    const saved = parseState(JSON.parse(JSON.stringify(revealPanel(PRESETS.talk.make(), 'watcher'))))!
    expect(groupOf(saved, 'watcher')).not.toBeNull()
    expect(panelEntries(saved).find((e) => e.id === 'watcher')).toMatchObject({ label: 'Running Tasks', open: true })
  })
  it('adds a System panel, closed in every preset, revealed by #/system', () => {
    expect(PANEL_IDS).toContain('system')
    expect(isPanelId('system')).toBe(true)
    expect(panelLabel('system')).toBe('System')
    expect(panelVerb('/system')).toBe('system')
    for (const p of Object.values(PRESETS)) {
      expect(groupOf(p.make(), 'system')).toBeNull()
      const s = revealPanel(p.make(), 'system')
      consistent(s)
      expect(groupOf(s, 'system')).not.toBeNull()
    }
  })
})

describe('ambient panel (naru task 3036)', () => {
  it('is a built-in panel titled Ambient, in the panels menu', () => {
    expect(PANEL_IDS).toContain('ambient')
    expect(panelLabel('ambient')).toBe('Ambient')
    expect(panelEntries(talk()).find((e) => e.id === 'ambient')).toMatchObject({ label: 'Ambient', where: 'closed' })
  })
  it('is revealed by #/ambient, the address every badge and the palette link to', () => {
    expect(panelVerb('/ambient')).toBe('ambient')
    expect(panelVerb('/ambient/x')).toBeNull()
  })
})

describe('knowledge base panel (naru task 3037)', () => {
  it('is a built-in panel titled Knowledge base, in the panels menu', () => {
    expect(PANEL_IDS).toContain('kb')
    expect(panelLabel('kb')).toBe('Knowledge base')
    expect(panelEntries(talk()).find((e) => e.id === 'kb')).toMatchObject({ label: 'Knowledge base', where: 'closed' })
  })
  it('is revealed by #/kb, the nav row and palette address, and by any note', () => {
    expect(panelVerb('/kb')).toBe('kb')
    expect(panelVerb('/kb/topics/agents/x.md')).toBe('kb')
    expect(panelVerb('/kb/')).toBeNull()
    expect(panelVerb('/kbx')).toBeNull()
  })
})

describe('workflows panel (naru task 3038, 3190)', () => {
  it('is one built-in panel titled Workflows; All workflows is gone', () => {
    expect(PANEL_IDS).not.toContain('workflows-all')
    expect(panelLabel('workflows')).toBe('Workflows')
    expect(panelEntries(talk()).filter((e) => /workflows/i.test(e.label))).toEqual([
      expect.objectContaining({ id: 'workflows', label: 'Workflows', where: 'closed' }),
    ])
  })
  it('a saved layout naming workflows-all loads it as workflows, never twice', () => {
    const json = (s: unknown) => JSON.parse(JSON.stringify(s).replaceAll('"workflows"', '"workflows-all"'))
    const alone = dropPanel(talk(), 'workflows', 'g-board', 'center')
    const back = parseState(json(alone))
    expect(back).not.toBeNull()
    consistent(back!)
    expect(groupOf(back!, 'workflows')).toBe(groupOf(alone, 'workflows'))
    // Both ids docked in different groups: the old one is dropped, not a duplicate.
    const both = json(alone)
    const gid = groupOf(alone, 'main')!
    both.groups[gid].tabs.push('workflows')
    const merged = parseState(both)
    expect(merged).not.toBeNull()
    consistent(merged!)
    expect(groupOf(merged!, 'workflows')).toBe(gid)
    expect(Object.values(merged!.groups).flatMap((g) => g.tabs).filter((t) => t === 'workflows')).toHaveLength(1)
  })
  it('is revealed by #/workflows, the nav row and palette address; a builder stays a page', () => {
    expect(panelVerb('/workflows')).toBe('workflows')
    expect(panelVerb('/workflows/12')).toBeNull()
    expect(panelVerb('/projects/2/workflows/12')).toBeNull()
  })
})

describe('library panel (naru task 3039)', () => {
  it('is a built-in panel titled Library, in the panels menu', () => {
    expect(PANEL_IDS).toContain('library')
    expect(panelLabel('library')).toBe('Library')
    expect(panelEntries(talk()).find((e) => e.id === 'library')).toMatchObject({ label: 'Library', where: 'closed' })
  })
  it('is revealed by #/library (the nav row and palette address), every tab, a run and the old Scripts addresses', () => {
    expect(panelVerb('/library')).toBe('library')
    expect(panelVerb('/library/scripts')).toBe('library')
    expect(panelVerb('/library/workflows')).toBe('library')
    expect(panelVerb('/library/scripts/runs/7')).toBe('library')
    expect(panelVerb('/scripts')).toBe('library')
    expect(panelVerb('/scripts/runs/7')).toBe('library')
    expect(panelVerb('/libraryx')).toBeNull()
    expect(panelVerb('/projects/2/library')).toBeNull()
  })
})

describe('settings panel (naru task 3040)', () => {
  it('is a built-in panel titled Settings, in the panels menu', () => {
    expect(PANEL_IDS).toContain('settings')
    expect(panelLabel('settings')).toBe('Settings')
    expect(panelEntries(talk()).find((e) => e.id === 'settings')).toMatchObject({ label: 'Settings', where: 'closed' })
  })
  it('is revealed by #/settings (the nav row and palette address) and every tab, never a project settings tab', () => {
    expect(panelVerb('/settings')).toBe('settings')
    expect(panelVerb('/settings/voice')).toBe('settings')
    expect(panelVerb('/settings/keyboard')).toBe('settings')
    expect(panelVerb('/settings/nonsense')).toBe('settings')
    expect(panelVerb('/settingsx')).toBeNull()
    expect(panelVerb('/settings/voice/x')).toBeNull()
    expect(panelVerb('/projects/2/settings')).toBeNull()
  })
})

describe('panel list and the retired nav zone (naru task 3173)', () => {
  it('lists every panel with where it sits and whether it is open', () => {
    const e = panelEntries(talk())
    expect(e.map((x) => x.id)).toEqual([...PANEL_IDS])
    const by = Object.fromEntries(e.map((x) => [x.id, x]))
    expect(by.chat).toMatchObject({ where: 'dock', open: true })
    expect(by.mark).toMatchObject({ where: 'dock', open: true })
    expect(by.terminal).toMatchObject({ where: 'dock', open: false })
    expect(by.workflows).toMatchObject({ where: 'closed', open: false })
  })
  it('every preset starts with the left zone: Mark above Panels, 360 wide, not folded', () => {
    for (const [id, preset] of Object.entries(PRESETS)) {
      const s = preset.make()
      consistent(s)
      expect(zonePanels(s, 'left'), id).toEqual(['mark', 'panels'])
      const tree = zoneTree(s, 'left')
      expect(tree.orientation, id).toBe('column')
      expect(tree.children.map((c) => c.ratio), id).toEqual([1, 2.7])
      expect(tree.children.map((c) => s.groups[(c.node as { id: string }).id].tabs), id).toEqual([['mark'], ['panels']])
      expect(zoneState(s, 'left'), id).toEqual({ collapsed: false, size: 360 })
      expect(zoneOpen(s, 'left'), id).toBe(true)
      expect(isVisible(s, 'mark'), id).toBe(true)
      expect(isVisible(s, 'panels'), id).toBe(true)
    }
  })
  it('a saved layout with nav panels loads them into the left zone and maps lastSpot {nav}', () => {
    const raw = JSON.parse(JSON.stringify(talk()))
    raw.nav = ['kb', 'settings']
    raw.lastSpot = { ...raw.lastSpot, library: { nav: true } }
    const s = parseState(raw)!
    consistent(s)
    expect(zonePanels(s, 'left')).toEqual(expect.arrayContaining(['kb', 'settings']))
    expect(zoneOf(s, 'kb')).toBe('left')
    expect(zoneOf(s, 'settings')).toBe('left')
    expect(s.lastSpot.library).toEqual({ zone: 'left' })
    expect(JSON.stringify(s)).not.toContain('"nav"')
    // None is lost: the zone keeps what it had, and each docked panel stays once.
    expect(zonePanels(s, 'left')).toEqual(expect.arrayContaining(['mark', 'panels']))
  })
  it('a pre-3173 layout with neither Mark nor Panels gains them in the left zone, once', () => {
    const raw = JSON.parse(JSON.stringify(withoutLeftZone(talk())))
    raw.nav = ['kb']
    const s = parseState(raw)!
    consistent(s)
    expect(zonePanels(s, 'left')).toEqual(['mark', 'panels', 'kb'])
    expect(zoneTree(s, 'left').orientation).toBe('column')
    // Saved again (no `nav` key) and the person closes them: they stay closed.
    const closed = JSON.parse(JSON.stringify(closePanel(closePanel(s, 'mark'), 'panels')))
    expect(zonePanels(parseState(closed)!, 'left')).toEqual(['kb'])
  })
  it('a nav panel already docked elsewhere stays where it is; unknown ids drop', () => {
    const raw = JSON.parse(JSON.stringify(talk()))
    raw.nav = ['chat', 'orb', 'kb', 'kb']
    const s = parseState(raw)!
    consistent(s)
    expect(zoneOf(s, 'chat')).toBeNull()
    expect(groupOf(s, 'chat')).not.toBeNull()
    expect(zoneOf(s, 'kb')).toBe('left')
    expect(JSON.stringify(s)).not.toContain('orb')
  })
  it('a layout whose only panels were in the nav survives as a left zone', () => {
    const raw = JSON.parse(JSON.stringify(talk()))
    for (const g of Object.values(raw.groups) as { tabs: string[] }[]) g.tabs = []
    raw.nav = ['main', 'chat']
    const s = parseState(raw)!
    expect(zonePanels(s, 'left')).toEqual(['main', 'chat'])
    consistent(s)
  })
  it('a layout saved before the nav zone loads', () => {
    const raw = JSON.parse(JSON.stringify(talk()))
    delete raw.nav
    consistent(parseState(raw)!)
  })
  it('a saved layout holding the retired orb panel loads without it (naru task 1798)', () => {
    const grouped = JSON.parse(JSON.stringify(talk()))
    grouped.groups['g-orb'] = { tabs: ['orb'], active: 'orb' }
    grouped.groups['g-main'].tabs.push('orb')
    grouped.lastSpot = { orb: { nav: true }, chat: { anchor: 'orb', edge: 'left' } }
    const b = parseState(grouped)!
    consistent(b)
    expect(JSON.stringify(b)).not.toContain('orb')
  })
  it('a saved layout holding the retired Inbox panel loads without it (naru task 3185)', () => {
    const raw = JSON.parse(JSON.stringify(talk()))
    // Its own group, a tab beside Main (in front), and a remembered spot.
    raw.groups['g-inbox'] = { tabs: ['inbox'], active: 'inbox' }
    raw.tree.children.push({ ratio: 1, node: { kind: 'leaf', id: 'g-inbox' } })
    raw.groups['g-main'].tabs.push('inbox')
    raw.groups['g-main'].active = 'inbox'
    raw.lastSpot = { ...raw.lastSpot, inbox: { anchor: 'main', edge: 'center' }, chat: { anchor: 'inbox', edge: 'left' } }
    const s = parseState(raw)!
    expect(s).not.toBeNull()
    consistent(s)
    expect(JSON.stringify(s)).not.toContain('inbox')
    expect(s.groups['g-inbox']).toBeUndefined()
    expect(s.groups['g-main'].active).toBe('main')
    expect(isVisible(s, 'main')).toBe(true)
  })
  it('a layout saved with the Diagrams panel keeps it as Workflows, wherever it sat', () => {
    const grouped = dropPanel(talk(), 'workflows', 'g-board', 'top')
    const legacy = (state: DockState) =>
      JSON.stringify(state).replaceAll('workflows', 'diagrams')
    const g = parseState(JSON.parse(legacy(grouped)))!
    consistent(g)
    expect(groupOf(g, 'workflows')).not.toBeNull()
    const inTheNav = { ...JSON.parse(JSON.stringify(talk())), nav: ['diagrams'] }
    const n = parseState(inTheNav)!
    expect(zoneOf(n, 'workflows')).toBe('left')
    const closed = closePanel(grouped, 'workflows')
    const c = parseState(JSON.parse(legacy(closed)))!
    expect(c.lastSpot.workflows).toEqual(closed.lastSpot.workflows)
    expect(JSON.stringify(c)).not.toContain('diagrams')
  })
  it('round-trips a closed panel whose last spot is the left zone', () => {
    const s = closePanel(dockToZone(talk(), 'chat', 'left'), 'chat')
    const back = parseState(JSON.parse(JSON.stringify(s)))!
    expect(back.lastSpot.chat).toEqual({ zone: 'left' })
  })
})

describe('dropPanel', () => {
  it('stacks on a centre drop and prunes the emptied group', () => {
    const s = dropPanel(talk(), 'chat', groupOf(talk(), 'main')!, 'center')
    consistent(s)
    expect(groupOf(s, 'chat')).toBe(groupOf(s, 'main'))
    expect(isVisible(s, 'chat')).toBe(true)
    expect(isVisible(s, 'main')).toBe(false)
    expect(collectLeafIds(s.tree)).not.toContain('g-chat')
  })
  it('splits on an edge drop', () => {
    const s = dropPanel(talk(), 'chat', 'g-main', 'bottom')
    consistent(s)
    expect(groupOf(s, 'chat')).not.toBe('g-main')
    expect(isVisible(s, 'chat')).toBe(true)
    expect(docked(s)).toHaveLength(7)
  })
  it('splits a tab off its own stack', () => {
    const s = dropPanel(talk(), 'terminal', 'g-work', 'right')
    consistent(s)
    expect(groupOf(s, 'terminal')).not.toBe('g-work')
    expect(groupOf(s, 'agents')).toBe('g-work')
  })
  it('is a no-op onto its own lone group', () => {
    const s = talk()
    expect(dropPanel(s, 'chat', 'g-chat', 'left')).toBe(s)
  })
  it('opens a closed panel at the drop', () => {
    const s = dropPanel(talk(), 'workflows', 'g-board', 'top')
    consistent(s)
    expect(isVisible(s, 'workflows')).toBe(true)
  })
  it('keeps ratios summing to the child count', () => {
    const s = dropPanel(dropPanel(talk(), 'chat', 'g-board', 'left'), 'chat', 'g-board', 'right')
    const sum = (n: typeof s.tree): number => n.children.reduce((a, c) => a + c.ratio, 0)
    expect(sum(s.tree)).toBeCloseTo(s.tree.children.length)
  })
})

describe('closePanel / revealPanel', () => {
  it('closes and prunes', () => {
    const s = closePanel(talk(), 'board')
    consistent(s)
    expect(closedPanels(s)).toContain('board')
    expect(isVisible(s, 'board')).toBe(false)
  })
  it('reopens beside the neighbour it left', () => {
    const closed = closePanel(talk(), 'board')
    const s = revealPanel(closed, 'board')
    consistent(s)
    expect(isVisible(s, 'board')).toBe(true)
    // It sat between main-column and chat: reopened in the root row.
    expect(s.tree.children.length).toBe(3)
  })
  it('reopens stacked when it was a tab', () => {
    const s = revealPanel(closePanel(talk(), 'terminal'), 'terminal')
    expect(groupOf(s, 'terminal')).toBe(groupOf(s, 'agents'))
  })
  it('falls back to the root right when its anchor is closed', () => {
    let s = closePanel(talk(), 'chat')
    s = closePanel(s, 'board')
    s = revealPanel(s, 'chat')
    consistent(s)
    expect(isVisible(s, 'chat')).toBe(true)
  })
  it('opens into an empty layout', () => {
    let s = talk()
    for (const p of docked(s)) s = closePanel(s, p as never)
    expect(s.tree.children).toHaveLength(0)
    s = revealPanel(s, 'main')
    consistent(s)
    expect(docked(s)).toEqual(['main'])
  })
  it('activates a background tab and is idempotent', () => {
    const s = revealPanel(talk(), 'terminal')
    expect(isVisible(s, 'terminal')).toBe(true)
    expect(revealPanel(s, 'terminal')).toBe(s)
  })
  it("a never-docked panel with no lastSpot joins Main's group, in front (naru task 3175)", () => {
    for (const p of Object.values(PRESETS)) {
      const s = revealPanel(p.make(), 'ambient')
      consistent(s)
      expect(isVisible(s, 'ambient')).toBe(true)
      expect(groupOf(s, 'ambient')).toBe(groupOf(s, 'main'))
      // No new column: the centre holds the same groups as before.
      expect(Object.keys(s.groups).sort()).toEqual(Object.keys(p.make().groups).sort())
    }
  })
  it('opening an open panel again only brings it forward, never a duplicate', () => {
    let s = revealPanel(PRESETS.dock.make(), 'kb')
    s = revealPanel(s, 'main')
    s = revealPanel(s, 'kb')
    consistent(s)
    expect(isVisible(s, 'kb')).toBe(true)
    expect(Object.values(s.groups).flatMap((g) => g.tabs).filter((t) => t === 'kb')).toHaveLength(1)
  })
  it('with Main closed, a never-docked panel lands at the right', () => {
    const s = revealPanel(closePanel(talk(), 'main'), 'workflows')
    consistent(s)
    expect(isVisible(s, 'workflows')).toBe(true)
    expect(s.tree.children.length).toBe(4)
  })
})

describe('activateTab / setRatios', () => {
  it('ignores a tab the group does not hold', () => {
    const s = talk()
    expect(activateTab(s, 'g-main', 'chat')).toBe(s)
  })
  it('writes the ratios of the split at the path', () => {
    const s = setRatios(talk(), [], [1, 2, 3])
    expect(s.tree.children.map((c) => c.ratio)).toEqual([1, 2, 3])
  })
})

describe('parse', () => {
  it('round-trips a state', () => {
    const s = dropPanel(talk(), 'chat', 'g-main', 'center')
    const back = parseState(JSON.parse(JSON.stringify(s)))
    expect(back).not.toBeNull()
    consistent(back!)
    expect(groupOf(back!, 'chat')).toBe('g-main')
  })
  it('drops unknown ids', () => {
    const raw = JSON.parse(JSON.stringify(talk()))
    raw.groups['g-chat'].tabs = ['nope']
    const s = parseState(raw)!
    consistent(s)
    expect(groupOf(s, 'chat')).toBeNull()
    expect(collectLeafIds(s.tree)).not.toContain('g-chat')
  })
  it('rejects a duplicated panel', () => {
    const raw = JSON.parse(JSON.stringify(talk()))
    raw.groups['g-chat'].tabs = ['main']
    expect(parseState(raw)).toBeNull()
  })
  it('rejects garbage and empty layouts', () => {
    expect(parseState(null)).toBeNull()
    expect(parseState({ tree: 3, groups: {} })).toBeNull()
    const raw = JSON.parse(JSON.stringify(talk()))
    for (const g of Object.values(raw.groups) as { tabs: string[] }[]) g.tabs = []
    expect(parseState(raw)).toBeNull()
  })
})

describe('store', () => {
  it('garbage reads as the default store', () => {
    for (const raw of ['x', { v: 2, layouts: [] }]) {
      const s = parseStore(raw)
      expect(s.active).toBe('dock')
      expect(s.layouts.map((l) => l.id)).toEqual(['talk', 'review', 'build', 'dock'])
    }
  })
  it('a broken built-in falls back to its preset, a broken user layout is dropped', () => {
    const s = defaultStore()
    const raw = JSON.parse(serializeStore(s))
    raw.layouts[0].state = { tree: 1 }
    raw.layouts.push({ id: 'u-1', name: 'Mine', state: { nope: true } })
    const back = parseStore(raw)
    expect(back.layouts.map((l) => l.id)).toEqual(['talk', 'review', 'build', 'dock'])
    consistent(back.layouts[0].state)
  })
  it('a v1 store restores a missing built-in; a bad active id falls to the first', () => {
    const back = parseStore({ v: 1, active: 'zzz', layouts: [] })
    expect(back.layouts.map((l) => l.id)).toEqual(['talk', 'review', 'build', 'dock'])
    expect(back.active).toBe('talk')
  })
  it('edits land in the active layout; + saves a copy under a unique name', () => {
    let s = selectLayout(defaultStore(), 'talk')
    s = updateActive(s, closePanel(s.layouts[0].state, 'chat'))
    expect(closedPanels(s.layouts[0].state)).toContain('chat')
    s = saveAs(s, 'Mine')
    s = saveAs(s, 'Mine')
    expect(s.layouts.map((l) => l.name).slice(4)).toEqual(['Mine', 'Mine 2'])
    expect(s.layouts[4].builtin).toBe(false)
    expect(closedPanels(s.layouts[4].state)).toContain('chat')
    expect(saveAs(s, '  ')).toBe(s)
  })
  it('selects, resets built-ins and deletes layouts', () => {
    let s = saveAs(defaultStore(), 'Mine')
    const mine = s.active
    s = updateActive(selectLayout(s, 'talk'), closePanel(PRESETS.talk.make(), 'chat'))
    s = resetLayout(s, 'talk')
    expect(groupOf(s.layouts[0].state, 'chat')).not.toBeNull()
    s = deleteLayout(selectLayout(s, mine), mine)
    expect(s.layouts).toHaveLength(4)
    expect(s.active).toBe('talk')
  })
})

describe('layout management', () => {
  it('renames any layout, refusing empty and duplicate names', () => {
    const s = defaultStore()
    const r = renameLayout(s, 'talk', '  Chat  ')
    expect(r.layouts[0]).toMatchObject({ id: 'talk', name: 'Chat', builtin: true })
    expect(renameLayout(s, 'talk', '  ')).toBe(s)
    expect(renameLayout(s, 'talk', 'Review')).toBe(s)
    expect(renameLayout(s, 'talk', 'Talk').layouts[0].name).toBe('Talk')
    expect(renameLayout(s, 'nope', 'X')).toBe(s)
  })
  it('deletes a built-in but never the last layout', () => {
    let s = deleteLayout(selectLayout(defaultStore(), 'talk'), 'talk')
    expect(s.layouts.map((l) => l.id)).toEqual(['review', 'build', 'dock'])
    expect(s.active).toBe('review')
    s = deleteLayout(deleteLayout(deleteLayout(s, 'review'), 'dock'), 'build')
    expect(s.layouts.map((l) => l.id)).toEqual(['build'])
    expect(deleteLayout(s, 'build')).toBe(s)
  })
  it('moves one step and stops at the ends', () => {
    const s = defaultStore()
    expect(moveLayout(s, 'talk', -1)).toBe(s)
    expect(moveLayout(s, 'dock', 1)).toBe(s)
    expect(moveLayout(s, 'talk', 1).layouts.map((l) => l.id)).toEqual(['review', 'talk', 'build', 'dock'])
    expect(moveLayout(s, 'build', -1).layouts.map((l) => l.id)).toEqual(['talk', 'build', 'review', 'dock'])
  })
  it('restores only the missing built-ins, appended, leaving the rest alone', () => {
    let s = saveAs(defaultStore(), 'Mine')
    s = renameLayout(s, 'review', 'Look')
    s = updateActive(selectLayout(s, 'build'), closePanel(s.layouts[2].state, 'chat'))
    const edited = s.layouts[2]
    s = deleteLayout(deleteLayout(deleteLayout(s, 'talk'), 'build'), 'dock')
    expect(missingBuiltins(s)).toEqual(['talk', 'build', 'dock'])
    const r = restoreDefaultLayouts(s)
    expect(r.layouts.map((l) => l.id).slice(0, 2)).toEqual(['review', s.layouts[1].id])
    expect(r.layouts.map((l) => l.id).slice(2)).toEqual(['talk', 'build', 'dock'])
    expect(r.layouts[0].name).toBe('Look')
    expect(r.layouts.map((l) => l.name)).not.toContain('Review')
    expect(closedPanels(r.layouts[3].state)).toEqual(closedPanels(PRESETS.build.make()))
    expect(closedPanels(r.layouts[3].state)).not.toEqual(closedPanels(edited.state))
    expect(restoreDefaultLayouts(r)).toBe(r)
  })
  it('a restored name that is taken gets a number', () => {
    let s = deleteLayout(defaultStore(), 'talk')
    s = renameLayout(s, 'review', 'Talk')
    expect(restoreDefaultLayouts(s).layouts.map((l) => l.name)).toEqual(['Talk', 'Build', 'Dock', 'Talk 2'])
  })
  it('a deleted built-in stays deleted across a reload; a rename survives', () => {
    let s = renameLayout(defaultStore(), 'review', 'Look')
    s = deleteLayout(s, 'talk')
    const back = parseStore(JSON.parse(serializeStore(s)))
    expect(back.active).toBe(s.active)
    expect(back.layouts.map((l) => l.id)).toEqual(['review', 'build', 'dock'])
    expect(back.layouts[0]).toMatchObject({ name: 'Look', builtin: true })
  })
  it('a legacy v1 store loads with every built-in present', () => {
    const v1 = { ...JSON.parse(serializeStore(defaultStore())), v: 1 }
    v1.layouts = v1.layouts.slice(1)
    const back = parseStore(v1)
    expect(back.v).toBe(3)
    expect(back.layouts.map((l) => l.id)).toEqual(['talk', 'review', 'build', 'dock'])
  })
  it('a v2 store with nothing left is the default store', () => {
    expect(parseStore({ v: 2, active: 'x', layouts: [] }).layouts).toHaveLength(4)
  })
  it('a v2 store gains the Dock layout once, last and not active; v3 keeps it deleted', () => {
    const v2 = { v: 2, active: 'review', layouts: [{ id: 'talk', name: 'Dock', state: PRESETS.talk.make() }, { id: 'review', name: 'Review', state: PRESETS.review.make() }] }
    const back = parseStore(JSON.parse(JSON.stringify(v2)))
    expect(back.v).toBe(3)
    expect(back.active).toBe('review')
    expect(back.layouts.map((l) => l.id)).toEqual(['talk', 'review', 'dock'])
    expect(back.layouts[2].name).toBe('Dock 2')
    const gone = parseStore(JSON.parse(serializeStore(deleteLayout(back, 'dock'))))
    expect(gone.layouts.map((l) => l.id)).toEqual(['talk', 'review'])
  })
})

describe('debouncedSaver', () => {
  it('writes only the last state after the wait, and flush writes at once', () => {
    vi.useFakeTimers()
    const saved: string[] = []
    const saver = debouncedSaver((s) => saved.push(s.active), 250)
    const a = { ...defaultStore(), active: 'a' }
    saver.schedule(a)
    saver.schedule({ ...a, active: 'b' })
    vi.advanceTimersByTime(249)
    expect(saved).toEqual([])
    vi.advanceTimersByTime(1)
    expect(saved).toEqual(['b'])
    saver.schedule({ ...a, active: 'c' })
    saver.flush()
    saver.flush()
    vi.advanceTimersByTime(1000)
    expect(saved).toEqual(['b', 'c'])
    vi.useRealTimers()
  })
})

describe('agent tabs (naru task 2313)', () => {
  const a = agentPanelId('job1')
  const b = agentPanelId('run:r2')
  it('opens beside Agents in its group, in front, labelled', () => {
    const s = openAgentPanel(talk(), a, 'naru live')
    consistent(s)
    const g = s.groups[groupOf(s, 'agents')!]
    expect(g.tabs.indexOf(a)).toBe(g.tabs.indexOf('agents') + 1)
    expect(g.active).toBe(a)
    expect(panelLabel(a, s)).toBe('naru live')
    expect(agentPanels(s)).toEqual([a])
  })
  it('a second card goes after the first; the same card again only focuses it', () => {
    let s = openAgentPanel(openAgentPanel(talk(), a, 'A'), b, 'B')
    const gid = groupOf(s, 'agents')!
    const at = s.groups[gid].tabs.indexOf('agents')
    expect(s.groups[gid].tabs.slice(at, at + 3)).toEqual(['agents', a, b])
    s = openAgentPanel(s, a, 'A again')
    consistent(s)
    expect(s.groups[gid].active).toBe(a)
    expect(agentPanels(s).filter((p) => p === a)).toHaveLength(1)
    expect(panelLabel(a, s)).toBe('A')
  })
  it('closing forgets it: no last spot, no label, not in the reopen menu', () => {
    const s = closePanel(openAgentPanel(talk(), a, 'A'), a)
    consistent(s)
    expect(agentPanels(s)).toEqual([])
    expect(s.lastSpot[a]).toBeUndefined()
    expect(s.labels?.[a]).toBeUndefined()
    expect(closedPanels(s)).not.toContain(a)
    expect(isVisible(s, 'agents')).toBe(true)
  })
  it('a fixed panel never anchors its last spot on an agent tab', () => {
    let s = openAgentPanel(talk(), a, 'A')
    s = closePanel(s, 'agents')
    const spot = s.lastSpot.agents
    expect(spot && 'anchor' in spot ? spot.anchor : null).toBe('terminal')
  })
  it('a dragged agent tab leaves no last spot once closed', () => {
    let s = openAgentPanel(talk(), a, 'A')
    s = dockToZone(s, a, 'left')
    expect(s.lastSpot[a]).toBeDefined()
    s = closePanel(s, a)
    expect(s.lastSpot[a]).toBeUndefined()
    consistent(s)
  })
  it('with Agents closed it opens on the right', () => {
    const s = openAgentPanel(closePanel(talk(), 'agents'), a, 'A')
    consistent(s)
    expect(isVisible(s, a)).toBe(true)
  })
  it('is draggable but never survives a reload', () => {
    expect(isDockPanelId(a)).toBe(true)
    expect(isDockPanelId('agent:')).toBe(false)
    const s = openAgentPanel(talk(), a, 'A')
    const back = parseState(JSON.parse(JSON.stringify(s)))!
    consistent(back)
    expect(agentPanels(back)).toEqual([])
    expect(isVisible(back, 'agents')).toBe(true)
  })
})

describe('custom panel tabs (naru task 2613)', () => {
  const p = customPanelId('builtin:project-stats')
  it('opens on the right, in front, labelled; opening again is idempotent', () => {
    const s = openCustomPanel(talk(), p, 'Project stats')
    consistent(s)
    expect(isVisible(s, p)).toBe(true)
    expect(panelLabel(p, s)).toBe('Project stats')
    expect(customPanels(s)).toEqual([p])
    const again = openCustomPanel(s, p, 'Other')
    consistent(again)
    expect(customPanels(again)).toEqual([p])
    expect(panelLabel(p, again)).toBe('Project stats')
  })
  it('falls back to a generic label and is a dock id only with a key', () => {
    expect(panelLabel(p)).toBe('Panel')
    expect(isCustomPanelId(p)).toBe(true)
    expect(isDockPanelId(p)).toBe(true)
    expect(isCustomPanelId('panel:')).toBe(false)
    expect(isDockPanelId('panel:')).toBe(false)
  })
  it('closing forgets it: no last spot, no label, never in the reopen menu', () => {
    let s = openCustomPanel(talk(), p, 'Project stats')
    s = dockToZone(s, p, 'left')
    expect(s.lastSpot[p]).toBeDefined()
    s = closePanel(s, p)
    consistent(s)
    expect(customPanels(s)).toEqual([])
    expect(s.lastSpot[p]).toBeUndefined()
    expect(s.labels?.[p]).toBeUndefined()
    expect(closedPanels(s)).not.toContain(p)
    expect(closedPanels(openCustomPanel(talk(), p, 'x'))).not.toContain(p)
  })
  it('never survives a reload, and the rest of the layout does', () => {
    const s = openCustomPanel(talk(), p, 'Project stats')
    const back = parseState(JSON.parse(JSON.stringify(s)))!
    consistent(back)
    expect(customPanels(back)).toEqual([])
    expect(isVisible(back, 'agents')).toBe(true)
  })
})

describe('plugin panel tabs (naru task 3024)', () => {
  const p = pluginPanelId('echo')
  const infos: PluginPanelInfo[] = [{ id: p, label: 'Echo' }]
  it('is a dock id only with a well-formed plugin id', () => {
    expect(isPluginPanelId(p)).toBe(true)
    expect(isDockPanelId(p)).toBe(true)
    for (const bad of ['plugin:', 'plugin:X', 'plugin:1a', 'plugin:a', 'plugin:a b', 'plugin:../x']) {
      expect(isPluginPanelId(bad)).toBe(false)
      expect(isDockPanelId(bad)).toBe(false)
    }
  })
  it('is labelled by the manifest title, by its id before the list answers', () => {
    expect(panelLabel(p, talk())).toBe('echo')
    const s = applyPluginPanels(talk(), infos)
    expect(panelLabel(p, s)).toBe('Echo')
  })
  it('is in the reopen menu after the built-ins, until docked', () => {
    const s = talk()
    expect(closedPanels(s)).not.toContain(p)
    expect(closedPanels(s, infos)).toEqual([...closedPanels(s), p])
    const opened = revealPanel(s, p)
    consistent(opened)
    expect(isVisible(opened, p)).toBe(true)
    expect(pluginPanels(opened)).toEqual([p])
    expect(closedPanels(opened, infos)).not.toContain(p)
  })
  it('remembers its last spot on close and is put back there', () => {
    let s = revealPanel(talk(), p)
    s = dockToZone(s, p, 'left')
    s = closePanel(s, p)
    expect(s.lastSpot[p]).toEqual({ zone: 'left' })
    expect(closedPanels(s, infos)).toContain(p)
    expect(zoneOf(revealPanel(s, p), p)).toBe('left')
  })
  it('survives a reload: parse keeps the tab, the nav entry and the last spot', () => {
    let s = revealPanel(talk(), p)
    const q = pluginPanelId('other')
    s = dockToZone(revealPanel(s, q), q, 'left')
    s = closePanel(dockToZone(s, p, 'left'), p)
    const back = parseState(JSON.parse(JSON.stringify(s)))!
    consistent(back)
    expect(zoneOf(back, q)).toBe('left')
    expect(back.lastSpot[p]).toEqual({ zone: 'left' })
    const docked = parseState(JSON.parse(JSON.stringify(revealPanel(talk(), p))))!
    expect(isVisible(docked, p)).toBe(true)
  })
  it('parse drops a malformed plugin id', () => {
    const raw = JSON.parse(JSON.stringify(revealPanel(talk(), p)))
    const g = Object.values(raw.groups as Record<string, { tabs: string[] }>).find((x) => x.tabs.includes(p))!
    g.tabs.push('plugin:Bad Id')
    const back = parseState(raw)!
    expect(pluginPanels(back)).toEqual([p])
  })
  it('a gone plugin drops its tab, last spot and label; a live one stays', () => {
    const q = pluginPanelId('gone')
    let s = revealPanel(revealPanel(talk(), p), q)
    s = closePanel(dockToZone(s, q, 'left'), q)
    s = revealPanel(dockToZone(s, q, 'left'), q)
    const next = applyPluginPanels(s, infos)
    consistent(next)
    expect(pluginPanels(next)).toEqual([p])
    expect(next.lastSpot[q]).toBeUndefined()
    expect(isVisible(next, p)).toBe(true)
    expect(isVisible(applyPluginPanels(s, []), p)).toBe(false)
  })
  it('an invalid plugin (listed, no panel) keeps its tab and label; an absent one drops', () => {
    const q = pluginPanelId('broken')
    let s = applyPluginPanels(revealPanel(revealPanel(talk(), p), q), [...infos, { id: q, label: 'Broken' }])
    s = closePanel(dockToZone(s, q, 'left'), q)
    s = revealPanel(s, q)
    const kept = applyPluginPanels(s, infos, [p, q])
    expect(pluginPanels(kept)).toContain(q)
    expect(panelLabel(q, kept)).toBe('Broken')
    expect(kept.lastSpot[q]).toBeDefined()
    const dropped = applyPluginPanels(s, infos, [p])
    expect(pluginPanels(dropped)).toEqual([p])
    expect(dropped.labels?.[q]).toBeUndefined()
  })
  it('is the same object when nothing changes, so it can run on every poll', () => {
    const once = applyPluginPanels(revealPanel(talk(), p), infos)
    expect(applyPluginPanels(once, infos)).toBe(once)
    const store = applyPluginPanelsToStore(defaultStore(), infos)
    expect(applyPluginPanelsToStore(store, infos)).toBe(store)
  })
  it('cleans every saved layout, not only the active one', () => {
    const base = defaultStore()
    const withTab = {
      ...base,
      layouts: base.layouts.map((l, i) => (i === 1 ? { ...l, state: revealPanel(l.state, p) } : l)),
    }
    const cleaned = applyPluginPanelsToStore(withTab, [])
    for (const l of cleaned.layouts) expect(pluginPanels(l.state)).toEqual([])
  })
})

describe('multi-instance panels (naru task 3071)', () => {
  const talk = () => PRESETS.talk.make()

  it('only terminal:<n>, n >= 2, is an instance id', () => {
    expect(isInstancePanelId('terminal:2')).toBe(true)
    expect(isInstancePanelId('terminal:17')).toBe(true)
    for (const bad of ['terminal', 'terminal:1', 'terminal:0', 'terminal:02', 'terminal:x', 'chat:2', 'terminal:'])
      expect(isInstancePanelId(bad)).toBe(false)
    expect(isDockPanelId('terminal:3')).toBe(true)
    expect(panelLabel('terminal:3')).toBe('Terminal 3')
  })

  it('the menu offers the next free instance only while Terminal is open', () => {
    const s = talk()
    expect(newInstancePanels(s)).toEqual(['terminal:2'])
    const two = revealPanel(s, nextInstanceId(s, 'terminal'))
    expect(groupOf(two, 'terminal:2')).not.toBeNull()
    expect(newInstancePanels(two)).toEqual(['terminal:3'])
    expect(closedPanels(two)).not.toContain('terminal:2')
    // Closing the first instance makes it a closed panel again; no new one is offered.
    const noBase = closePanel(two, 'terminal')
    expect(closedPanels(noBase)).toContain('terminal')
    expect(newInstancePanels(noBase)).toEqual([])
  })

  it('opens four terminals, each its own tab, arranged by drops', () => {
    let s = talk()
    for (let i = 0; i < 3; i++) s = revealPanel(s, nextInstanceId(s, 'terminal'))
    expect(panelInstances(s, 'terminal').sort()).toEqual(['terminal', 'terminal:2', 'terminal:3', 'terminal:4'])
    s = dropPanel(s, 'terminal:3', groupOf(s, 'terminal:2')!, 'bottom')
    s = dropPanel(s, 'terminal:4', groupOf(s, 'terminal:2')!, 'center')
    expect(new Set(panelInstances(s, 'terminal').map((p) => groupOf(s, p))).size).toBe(3)
  })

  it('a closed instance is forgotten, and its number is reused', () => {
    let s = revealPanel(talk(), 'terminal:2')
    s = dropPanel(s, 'terminal:2', groupOf(s, 'chat')!, 'left')
    s = closePanel(s, 'terminal:2')
    expect(groupOf(s, 'terminal:2')).toBeNull()
    expect(s.lastSpot['terminal:2']).toBeUndefined()
    expect(nextInstanceId(s, 'terminal')).toBe('terminal:2')
  })

  it('instances survive a save and reload', () => {
    let s = talk()
    s = revealPanel(s, 'terminal:2')
    s = dockToZone(s, 'terminal:3', 'left')
    const back = parseState(JSON.parse(JSON.stringify(s)))!
    expect(groupOf(back, 'terminal:2')).toBe(groupOf(s, 'terminal:2'))
    expect(zoneOf(back, 'terminal:3')).toBe('left')
  })
})

describe('project tabs (naru task 3073)', () => {
  const a = projectPanelId(7)
  const b = projectPanelId(12)
  const long = 'A project name well over twenty-five characters'
  it('opens beside Main in its group, in front; a second goes after the first', () => {
    let s = openProjectPanel(talk(), a, 'naru')
    consistent(s)
    const gid = groupOf(s, 'main')!
    expect(s.groups[gid].active).toBe(a)
    s = openProjectPanel(s, b, 'vox')
    consistent(s)
    const at = s.groups[gid].tabs.indexOf('main')
    expect(s.groups[gid].tabs.slice(at, at + 3)).toEqual(['main', a, b])
    expect(projectPanels(s).sort()).toEqual([b, a].sort())
  })
  it('opening an open project only focuses it', () => {
    let s = openProjectPanel(openProjectPanel(talk(), a, 'naru'), b, 'vox')
    const gid = groupOf(s, 'main')!
    s = openProjectPanel(s, a, 'naru')
    consistent(s)
    expect(s.groups[gid].active).toBe(a)
    expect(projectPanels(s).filter((p) => p === a)).toHaveLength(1)
  })
  it('labels: cut to 25 characters with an ellipsis, the full name kept for the hover', () => {
    const s = openProjectPanel(talk(), a, long)
    expect(panelLabel(a, s)).toBe('A project name well over…')
    expect([...panelLabel(a, s)]).toHaveLength(25)
    expect(panelFullLabel(a, s)).toBe(long)
    expect(panelLabel(projectPanelId(9))).toBe('Project 9')
  })
  it('closing forgets it and hands the front to the tab on its left', () => {
    let s = openProjectPanel(openProjectPanel(talk(), a, 'naru'), b, 'vox')
    s = closePanel(s, b)
    consistent(s)
    expect(projectPanels(s)).toEqual([a])
    expect(s.groups[groupOf(s, 'main')!].active).toBe(a)
    expect(s.lastSpot[b]).toBeUndefined()
    expect(s.labels?.[b]).toBeUndefined()
    expect(closedPanels(s)).not.toContain(b)
    s = closePanel(s, a)
    expect(s.groups[groupOf(s, 'main')!].active).toBe('main')
  })
  it('with Main closed it opens on the right', () => {
    const s = openProjectPanel(closePanel(talk(), 'main'), a, 'naru')
    consistent(s)
    expect(groupOf(s, a)).not.toBeNull()
  })
  it('is transient: a reload drops it', () => {
    const s = openProjectPanel(talk(), a, 'naru')
    const back = parseState(JSON.parse(JSON.stringify(s)))
    expect(back && projectPanels(back)).toEqual([])
  })
  it('is a dock panel id only for a positive integer', () => {
    expect(isProjectPanelId('project:7')).toBe(true)
    expect(isDockPanelId('project:7')).toBe(true)
    for (const v of ['project:', 'project:0', 'project:x', 'project:07', 7]) expect(isProjectPanelId(v)).toBe(false)
  })
  it('applyProjectNames follows a rename and is a no-op otherwise', () => {
    const s = openProjectPanel(talk(), a, 'Project 7')
    const renamed = applyProjectNames(s, [{ id: 7, name: 'naru' }, { id: 8, name: 'other' }])
    expect(panelFullLabel(a, renamed)).toBe('naru')
    expect(renamed.labels?.[projectPanelId(8)]).toBeUndefined()
    expect(applyProjectNames(renamed, [{ id: 7, name: 'naru' }])).toBe(renamed)
  })
})

describe('workflow tabs (naru task 3091)', () => {
  const a = workflowPanelId(156)
  const b = workflowPanelId(14)
  const withAll = () => dropPanel(talk(), 'workflows', 'g-board', 'center')
  it('opens beside the panel it came from, in front; two can be open at once', () => {
    let s = openWorkflowPanel(withAll(), a, 'UI Test 2421', 'workflows')
    consistent(s)
    const gid = groupOf(s, 'workflows')!
    expect(s.groups[gid].active).toBe(a)
    s = openWorkflowPanel(s, b, 'KB: cleanup', 'workflows')
    consistent(s)
    const at = s.groups[gid].tabs.indexOf('workflows')
    expect(s.groups[gid].tabs.slice(at, at + 3)).toEqual(['workflows', a, b])
    expect(workflowPanels(s).sort()).toEqual([a, b].sort())
    // Never Main's tab, never a project tab.
    expect(s.groups[groupOf(s, 'main')!].active).toBe('main')
    expect(projectPanels(s)).toEqual([])
    expect(panelLabel(a, s)).toBe('UI Test 2421')
    expect(panelLabel(workflowPanelId(9))).toBe('Workflow 9')
  })
  it('opening an open workflow only focuses it', () => {
    let s = openWorkflowPanel(openWorkflowPanel(withAll(), a, 'x', 'workflows'), b, 'y', 'workflows')
    s = openWorkflowPanel(s, a, 'x', 'workflows')
    consistent(s)
    expect(s.groups[groupOf(s, a)!].active).toBe(a)
    expect(workflowPanels(s).filter((p) => p === a)).toHaveLength(1)
  })
  it('with the opener closed it opens on the right', () => {
    const s = openWorkflowPanel(talk(), a, 'x', 'workflows')
    consistent(s)
    expect(groupOf(s, a)).not.toBeNull()
  })
  it('closing forgets it; a reload drops it', () => {
    const s = openWorkflowPanel(withAll(), a, 'x', 'workflows')
    const back = parseState(JSON.parse(JSON.stringify(s)))
    expect(back && workflowPanels(back)).toEqual([])
    const closed = closePanel(s, a)
    consistent(closed)
    expect(workflowPanels(closed)).toEqual([])
    expect(closed.labels?.[a]).toBeUndefined()
    expect(closed.lastSpot[a]).toBeUndefined()
    expect(closedPanels(closed)).not.toContain(a)
  })
  it('is a dock panel id only for a positive integer', () => {
    expect(isWorkflowPanelId('workflow:7')).toBe(true)
    expect(isDockPanelId('workflow:7')).toBe(true)
    for (const v of ['workflow:', 'workflow:0', 'workflow:x', 'workflow:07', 7]) expect(isWorkflowPanelId(v)).toBe(false)
  })
})

describe('edge zones (naru task 3131)', () => {
  const dock = () => PRESETS.dock.make()
  it('the Dock preset puts Agents right and the conversation at the bottom', () => {
    const s = dock()
    consistent(s)
    expect(zonePanels(s, 'right')).toEqual(['agents'])
    expect(zonePanels(s, 'bottom')).toEqual(['chat', 'board', 'terminal'])
    expect(zonePanels(s, 'left')).toEqual(['mark', 'panels'])
    expect(isVisible(s, 'agents')).toBe(true)
    expect(isVisible(s, 'chat')).toBe(true)
    expect(isVisible(s, 'board')).toBe(false)
  })
  it('any panel docks into any zone, leaving where it was and remembering it', () => {
    for (const z of ['left', 'right', 'bottom'] as const) {
      const s = dockToZone(talk(), 'chat', z)
      consistent(s)
      expect(zoneOf(s, 'chat')).toBe(z)
      expect(isVisible(s, 'chat')).toBe(true)
      expect(zoneOfGroup(groupOf(s, 'chat')!)).toBe(z)
      // g-chat emptied and was pruned from the tree.
      expect(collectLeafIds(s.tree)).not.toContain('g-chat')
      expect(s.lastSpot.chat).toEqual({ anchor: 'board', edge: 'right' })
    }
  })
  it('a centre drop on a zone group stacks it there', () => {
    const s = dropPanel(dock(), 'main', 'zone:right', 'center')
    consistent(s)
    expect(s.groups['zone:right'].tabs).toEqual(['agents', 'main'])
    expect(isVisible(s, 'main')).toBe(true)
  })
  it('a panel leaves a zone for the tree, and the emptied zone has no group', () => {
    const s = dropPanel(dock(), 'agents', 'g-main', 'right')
    consistent(s)
    expect(zonePanels(s, 'right')).toEqual([])
    expect(s.groups['zone:right']).toBeUndefined()
    expect(zoneOpen(s, 'right')).toBe(false)
  })
  it('reorders within a zone', () => {
    const s = dockToZone(dock(), 'terminal', 'bottom', 0)
    expect(zonePanels(s, 'bottom')).toEqual(['terminal', 'chat', 'board'])
    expect(dockToZone(dock(), 'chat', 'bottom', 2).groups['zone:bottom'].tabs).toEqual(['board', 'chat', 'terminal'])
  })
  it('folds to a strip: nothing in it is visible, its shortcut unfolds it', () => {
    let s = toggleZone(dock(), 'bottom')
    expect(zoneState(s, 'bottom').collapsed).toBe(true)
    expect(isVisible(s, 'chat')).toBe(false)
    expect(zoneOpen(s, 'bottom')).toBe(false)
    s = toggleZone(s, 'bottom')
    expect(isVisible(s, 'chat')).toBe(true)
    // An empty zone has nothing to fold.
    const d = closePanel(closePanel(dock(), 'mark'), 'panels')
    expect(toggleZone(d, 'left')).toBe(d)
  })
  it('a strip icon unfolds with that panel in front; its front icon folds again', () => {
    let s = toggleZone(dock(), 'bottom')
    s = zoneIconClick(s, 'bottom', 'board')
    expect(isVisible(s, 'board')).toBe(true)
    s = zoneIconClick(s, 'bottom', 'board')
    expect(zoneState(s, 'bottom').collapsed).toBe(true)
  })
  it('fold all folds every open zone, and the next press reopens only those', () => {
    let s = toggleZone(dockToZone(dock(), 'projects', 'left'), 'left')
    s = foldAll(s)
    expect(zoneOpen(s, 'right') || zoneOpen(s, 'bottom') || zoneOpen(s, 'left')).toBe(false)
    expect(s.folded).toEqual(['right', 'bottom'])
    s = foldAll(s)
    expect(zoneOpen(s, 'right')).toBe(true)
    expect(zoneOpen(s, 'bottom')).toBe(true)
    expect(zoneOpen(s, 'left')).toBe(false)
    expect(s.folded).toEqual([])
  })
  it('a reveal unfolds the zone; a closed zoned panel reopens in its zone', () => {
    let s = toggleZone(dock(), 'bottom')
    s = revealPanel(s, 'board')
    expect(isVisible(s, 'board')).toBe(true)
    s = closePanel(s, 'board')
    expect(s.lastSpot.board).toEqual({ zone: 'bottom' })
    s = revealPanel(toggleZone(s, 'bottom'), 'board')
    expect(zoneOf(s, 'board')).toBe('bottom')
    expect(isVisible(s, 'board')).toBe(true)
    consistent(s)
  })
  it('an agent tab opens beside Agents in its zone, unfolding it', () => {
    const a = agentPanelId('job1')
    const s = openAgentPanel(toggleZone(dock(), 'right'), a, 'A')
    expect(zonePanels(s, 'right')).toEqual(['agents', a])
    expect(isVisible(s, a)).toBe(true)
  })
  it('sizes clamp and everything survives a reload', () => {
    let s = setZoneSize(dock(), 'right', 5)
    expect(zoneState(s, 'right').size).toBe(160)
    // The bottom zone's height floor is half a side's width floor (task 3179).
    expect(zoneState(setZoneSize(s, 'bottom', 5), 'bottom').size).toBe(80)
    expect(zoneState(parseState(JSON.parse(JSON.stringify(setZoneSize(s, 'bottom', 100))))!, 'bottom').size).toBe(100)
    s = setZoneSize(s, 'bottom', 333.4)
    s = foldAll(dockToZone(s, 'projects', 'left'))
    const back = parseState(JSON.parse(JSON.stringify(s)))!
    consistent(back)
    expect(zonePanels(back, 'left')).toEqual(['mark', 'projects', 'panels'])
    expect(zoneState(back, 'right')).toEqual({ collapsed: true, size: 160 })
    expect(zoneState(back, 'bottom')).toEqual({ collapsed: true, size: 333 })
    expect(back.folded).toEqual(['left', 'right', 'bottom'])
    expect(foldAll(back).folded).toEqual([])
  })
  it('a layout whose only panels are zoned is kept, and an old layout has open default zones', () => {
    let s = dockToZone(dock(), 'main', 'left')
    expect(s.tree.children).toHaveLength(0)
    s = parseState(JSON.parse(JSON.stringify(s)))!
    expect(zonePanels(s, 'left')).toEqual(['mark', 'main', 'panels'])
    const old = parseState(JSON.parse(JSON.stringify(talk())))!
    expect(zoneState(old, 'bottom')).toEqual({ collapsed: false, size: 260 })
  })
  it('the menu lists a zoned panel as open', () => {
    expect(closedPanels(dock())).not.toContain('agents')
    expect(closedPanels(dock())).toContain('projects')
  })
})

describe('edge zones as split trees (naru task 3132)', () => {
  const dock = () => PRESETS.dock.make()
  const shape = (n: PaneNode<'group'>): unknown => (n.kind === 'leaf' ? n.id : { o: n.orientation, c: n.children.map((c) => shape(c.node)) })
  // A root holding one split (a top/bottom drop under the row root) reads as that split.
  const top = (r: PaneNode<'group'>): PaneNode<'group'> => (r.kind === 'split' && r.children.length === 1 ? r.children[0].node : r)
  it('an edge drop splits each zone both ways, in the zone and not the centre', () => {
    // The left zone's Mark and Panels are closed first, so each zone starts alike.
    const bare = closePanel(closePanel(dock(), 'mark'), 'panels')
    for (const z of ZONE_IDS) {
      const base = dockToZone(bare, 'projects', z)
      const gid = groupOf(base, 'projects')!
      const centre = shape(base.tree)
      for (const [edge, o] of [['right', 'row'], ['bottom', 'column']] as const) {
        const s = dropPanel(base, 'kb', gid, edge)
        consistent(s)
        expect(zoneOf(s, 'kb')).toBe(z)
        expect(groupOf(s, 'kb')).not.toBe(gid)
        expect(shape(top(zoneTree(s, z)))).toEqual({ o, c: [gid, groupOf(s, 'kb')] })
        expect(shape(s.tree)).toEqual(centre)
        expect(isVisible(s, 'kb') && isVisible(s, 'projects')).toBe(true)
      }
    }
  })
  it('a group that is one half of a zone split splits again the other way', () => {
    let s = dropPanel(dock(), 'kb', 'zone:right', 'right')
    s = dropPanel(s, 'projects', groupOf(s, 'kb')!, 'bottom')
    consistent(s)
    expect(shape(zoneTree(s, 'right'))).toEqual({ o: 'row', c: ['zone:right', { o: 'column', c: [groupOf(s, 'kb'), groupOf(s, 'projects')] }] })
    expect(zonePanels(s, 'right')).toEqual(['agents', 'kb', 'projects'])
  })
  it('a tab moves from the centre into a zone split, from a zone group to the centre and to another zone', () => {
    let s = dropPanel(dock(), 'main', 'zone:bottom', 'left')
    consistent(s)
    expect(s.tree.children).toHaveLength(0)
    expect(shape(zoneTree(s, 'bottom'))).toEqual({ o: 'row', c: [groupOf(s, 'main'), 'zone:bottom'] })
    s = dropPanel(s, 'chat', 'zone:right', 'top')
    consistent(s)
    expect(zoneOf(s, 'chat')).toBe('right')
    s = dockToCenter(s, 'board')
    consistent(s)
    expect(zoneOf(s, 'board')).toBeNull()
    expect(collectLeafIds(s.tree)).toEqual([groupOf(s, 'board')])
    // Stacks within a zone group.
    s = dropPanel(s, 'board', groupOf(s, 'main')!, 'center')
    expect(s.groups[groupOf(s, 'main')!].tabs).toEqual(['main', 'board'])
  })
  it('emptying a zone split group prunes it from the zone tree', () => {
    let s = dropPanel(dock(), 'kb', 'zone:right', 'bottom')
    s = dropPanel(s, 'kb', 'g-main', 'center')
    consistent(s)
    expect(collectLeafIds(zoneTree(s, 'right'))).toEqual(['zone:right'])
  })
  it('a zone divider sets the zone tree ratios only', () => {
    let s = dropPanel(dock(), 'kb', 'zone:right', 'right')
    const centre = JSON.stringify(s.tree)
    s = setRatios(s, [], [1.5, 0.5], 'right')
    expect(zoneTree(s, 'right').children.map((c) => c.ratio)).toEqual([1.5, 0.5])
    expect(JSON.stringify(s.tree)).toBe(centre)
  })
  it('folding keeps the zone split: unfolding restores splits, ratios and front tabs', () => {
    let s = dropPanel(dock(), 'kb', 'zone:bottom', 'right')
    s = dropPanel(s, 'projects', groupOf(s, 'kb')!, 'center')
    s = setRatios(s, [], [0.7, 1.3], 'bottom')
    s = activateTab(s, 'zone:bottom', 'board')
    const before = JSON.stringify([zoneTree(s, 'bottom'), s.groups])
    let f = toggleZone(s, 'bottom')
    expect(zonePanels(f, 'bottom')).toEqual(['chat', 'board', 'terminal', 'kb', 'projects'])
    expect(isVisible(f, 'board') || isVisible(f, 'projects')).toBe(false)
    f = toggleZone(f, 'bottom')
    expect(JSON.stringify([zoneTree(f, 'bottom'), f.groups])).toBe(before)
    f = foldAll(foldAll(s))
    expect(JSON.stringify([zoneTree(f, 'bottom'), f.groups])).toBe(before)
    // A strip icon in a split group unfolds with it in front.
    f = zoneIconClick(toggleZone(s, 'bottom'), 'bottom', 'kb')
    expect(isVisible(f, 'kb')).toBe(true)
  })
  it('zone trees, ratios, folds and sizes round-trip through the store', () => {
    let s = dropPanel(dock(), 'kb', 'zone:right', 'right')
    s = dropPanel(s, 'projects', groupOf(s, 'kb')!, 'bottom')
    s = setRatios(s, [], [0.4, 1.6], 'right')
    s = setZoneSize(toggleZone(s, 'bottom'), 'right', 444)
    const store = updateActive(defaultStore(), s)
    const back = parseStore(JSON.parse(serializeStore(store))).layouts.find((l) => l.id === store.active)!.state
    consistent(back)
    expect(shape(zoneTree(back, 'right'))).toEqual(shape(zoneTree(s, 'right')))
    expect(zoneTree(back, 'right').children.map((c) => c.ratio)).toEqual([0.4, 1.6])
    expect(zoneState(back, 'bottom').collapsed).toBe(true)
    expect(zoneState(back, 'right').size).toBe(444)
    expect(back.groups).toEqual(s.groups)
  })
  it('a 3131-shape layout (one zone:<side> stack, no zone trees) loads with every zone panel', () => {
    const legacy = {
      tree: { kind: 'split', id: 'r', orientation: 'row', children: [{ ratio: 1, node: { kind: 'leaf', contentKind: 'group', id: 'g-main' } }] },
      groups: {
        'g-main': { tabs: ['main'], active: 'main' },
        'zone:right': { tabs: ['agents', 'kb'], active: 'kb' },
        'zone:bottom': { tabs: ['chat', 'board', 'terminal'], active: 'board' },
      },
      lastSpot: {},
      zones: { bottom: { collapsed: true, size: 300 } },
      folded: [],
    }
    const s = parseStore({ v: 3, active: 'x', layouts: [{ id: 'x', name: 'Mine', state: legacy }] }).layouts[0].state
    consistent(s)
    expect(zonePanels(s, 'right')).toEqual(['agents', 'kb'])
    expect(zonePanels(s, 'bottom')).toEqual(['chat', 'board', 'terminal'])
    expect(s.groups['zone:right'].active).toBe('kb')
    expect(collectLeafIds(zoneTree(s, 'bottom'))).toEqual(['zone:bottom'])
    expect(zoneState(s, 'bottom')).toEqual({ collapsed: true, size: 300 })
    // And it splits like any zone.
    const t = dropPanel(s, 'projects', 'zone:right', 'bottom')
    consistent(t)
    expect(zonePanels(t, 'right')).toEqual(['agents', 'kb', 'projects'])
  })
  it('a leaf in the wrong tree or in two trees is pruned or rejected', () => {
    const s = dropPanel(dock(), 'kb', 'zone:right', 'bottom')
    const raw = JSON.parse(JSON.stringify(s))
    raw.zoneTrees.left = raw.zoneTrees.right
    expect(parseState(raw)).toBeNull()
    const raw2 = JSON.parse(JSON.stringify(s))
    raw2.zoneTrees.left = { kind: 'split', id: 'q', orientation: 'row', children: [{ ratio: 1, node: { kind: 'leaf', id: 'ghost' } }] }
    const back = parseState(raw2)!
    consistent(back)
    // No zoned panel is lost: its group rejoins the zone's tree.
    expect(zonePanels(back, 'left')).toEqual(['mark', 'panels'])
  })
})

describe('fitZones (naru task 3133)', () => {
  it('leaves zones that fit at their saved sizes', () => {
    expect(fitZones({ left: 320, right: 380, bottom: 260 }, { width: 1400, height: 800 })).toEqual({ left: 320, right: 380, bottom: 260 })
  })
  it('shrinks both side zones in proportion so the centre keeps its minimum', () => {
    const room = { width: 700, height: 800 }
    const out = fitZones({ left: 1200, right: 1200 }, room)
    expect(out.left).toBe(230)
    expect(out.right).toBe(230)
    expect(room.width - out.left! - out.right!).toBeGreaterThanOrEqual(CENTER_MIN_WIDTH)
    const uneven = fitZones({ left: 320, right: 380 }, { width: 500, height: 800 })
    expect(uneven.left! / uneven.right!).toBeCloseTo(320 / 380, 1)
    expect(500 - uneven.left! - uneven.right!).toBeGreaterThanOrEqual(CENTER_MIN_WIDTH)
  })
  it('shrinks one open side zone alone, and to nothing when there is no room', () => {
    expect(fitZones({ right: 380 }, { width: 500, height: 800 })).toEqual({ right: 260 })
    expect(fitZones({ left: 320, right: 380 }, { width: 200, height: 800 })).toEqual({ left: 0, right: 0 })
  })
  it('caps the bottom zone so the centre row keeps its minimum height', () => {
    const out = fitZones({ bottom: 600 }, { width: 1400, height: 600 })
    expect(out.bottom).toBe(600 - CENTER_MIN_HEIGHT)
    expect(fitZones({ bottom: 260 }, { width: 1400, height: 600 }).bottom).toBe(260)
  })
  it('never touches the saved sizes', () => {
    const s = setZoneSize(setZoneSize(PRESETS.dock.make(), 'left', 1200), 'right', 1200)
    const before = JSON.stringify(s)
    const sizes = { left: zoneState(s, 'left').size, right: zoneState(s, 'right').size }
    fitZones(sizes, { width: 700, height: 800 })
    expect(sizes).toEqual({ left: 1200, right: 1200 })
    expect(JSON.stringify(s)).toBe(before)
  })
  it('zoneMaxSize stops a resize at the centre minimum', () => {
    expect(zoneMaxSize('left', { left: 300, right: 200 }, { width: 900, height: 700 })).toBe(900 - CENTER_MIN_WIDTH - 200)
    expect(zoneMaxSize('right', { left: 300, right: 200 }, { width: 900, height: 700 })).toBe(900 - CENTER_MIN_WIDTH - 300)
    expect(zoneMaxSize('bottom', { bottom: 260 }, { width: 900, height: 700 })).toBe(700 - CENTER_MIN_HEIGHT)
    expect(zoneMaxSize('left', { right: 900 }, { width: 900, height: 700 })).toBe(0)
  })
})
