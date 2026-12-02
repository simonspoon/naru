// The Panels panel's list model (naru task 3172, docs/dock.md "Panels panel"):
// every dock panel, grouped, built from `PANEL_IDS` and the installed plugins'
// panels rather than a copy of the old sidebar, so a panel added to the dock
// shows up here without touching this file (an unmapped one lands in
// "Plugins"). Side-effect free; the component is `PanelsPanel.tsx`.

import {
  isVisible,
  panelEntries,
  panelInstances,
  RAIL_GLYPH,
  type BasePanelId,
  type DockState,
  type PanelId,
  type PluginPanelInfo,
} from './dockLayout'
import { CC_PLUGIN_ID } from './ccRedirect'

export type PanelRow = {
  id: PanelId
  label: string
  glyph: string
  /** Showing now (`isVisible`): the row's green dot. */
  open: boolean
  /** A badge: the Inbox's unread count, or the Terminal's open instances. */
  count?: number
  /** A plugin page with no dock panel: the row follows this address instead
   *  of revealing a panel. */
  href?: string
}

/** A plugin page listed in the nav that has no dock panel (`navRows`). */
export type PluginPageRow = { id: string; label: string; href: string }

export type PanelGroup = { name: string; rows: PanelRow[] }

/** Each group's base panels, in listed order. An id in none of them goes to
 *  `Plugins`, so a panel added to `PANEL_IDS` is never dropped. */
const GROUPS: Record<string, BasePanelId[]> = {
  Work: ['inbox', 'projects', 'main'],
  Agents: ['agents', 'terminal', 'watcher', 'workflows', 'workflows-all', 'chat'],
  Knowledge: ['kb', 'library', 'board', 'ambient'],
  System: ['system', 'mark', 'mic', 'audio', 'settings'],
}

const GROUP_ORDER = ['Work', 'Agents', 'Knowledge', 'System', 'Plugins']

/** The main panel is the task views the project tabs use: listed as "Tasks". */
const LABEL_OVERRIDE: Partial<Record<BasePanelId, string>> = { main: 'Tasks' }

const PLUGIN_GLYPH = '⬡'

export function panelsList(
  state: DockState,
  plugins: readonly PluginPanelInfo[],
  unread: number,
  pages: readonly PluginPageRow[] = [],
): PanelGroup[] {
  const by = new Map<string, PanelRow[]>(GROUP_ORDER.map((g) => [g, []]))
  const rows = new Map<BasePanelId, PanelRow>()
  for (const e of panelEntries(state)) {
    if (e.id === 'panels') continue
    const row: PanelRow = {
      id: e.id,
      label: LABEL_OVERRIDE[e.id] ?? e.label,
      glyph: RAIL_GLYPH[e.id],
      open: e.open,
    }
    if (e.id === 'inbox' && unread > 0) row.count = unread
    if (e.id === 'terminal') {
      const n = panelInstances(state, 'terminal').length
      if (n >= 2) row.count = n
    }
    rows.set(e.id, row)
  }
  const placed = new Set<BasePanelId>()
  for (const [name, ids] of Object.entries(GROUPS)) {
    for (const id of ids) {
      const row = rows.get(id)
      if (!row) continue
      by.get(name)!.push(row)
      placed.add(id)
    }
  }
  for (const [id, row] of rows) if (!placed.has(id)) by.get('Plugins')!.push(row)
  for (const p of plugins) {
    const row: PanelRow = { id: p.id, label: p.label, glyph: PLUGIN_GLYPH, open: isVisible(state, p.id) }
    // The CC dashboard is the "Dashboard" of the Work group; any other
    // plugin's panel is a plugin.
    by.get(p.id === `plugin:${CC_PLUGIN_ID}` ? 'Work' : 'Plugins')!.push(row)
  }
  for (const p of pages) {
    by.get('Plugins')!.push({ id: `plugin:${p.id}`, label: p.label, glyph: PLUGIN_GLYPH, open: false, href: p.href })
  }
  return GROUP_ORDER.map((name) => ({ name, rows: by.get(name)! })).filter((g) => g.rows.length > 0)
}

/** The groups narrowed to rows whose label contains `query` (case-insensitive);
 *  a group left with no rows is dropped. A blank query is every group. */
export function filterPanels(groups: readonly PanelGroup[], query: string): PanelGroup[] {
  const q = query.trim().toLowerCase()
  if (q === '') return [...groups]
  return groups
    .map((g) => ({ name: g.name, rows: g.rows.filter((r) => r.label.toLowerCase().includes(q)) }))
    .filter((g) => g.rows.length > 0)
}

/** Where each built-in panel's row goes on the phone tier (naru task 3173),
 *  which has no dock to reveal into: the panel's page. A panel with no page
 *  there (Chat, Whiteboard, Mark, Mic, Audio, per-project Workflows) is left
 *  out, and the Agents panel is the tab bar's own slot. */
const PHONE_ROUTES: Partial<Record<BasePanelId, string>> = {
  inbox: '#/inbox',
  projects: '#/projects',
  main: '#/',
  terminal: '#/terminal',
  watcher: '#/agent-watcher',
  system: '#/system',
  'workflows-all': '#/workflows',
  kb: '#/kb',
  library: '#/library',
  ambient: '#/ambient',
  settings: '#/settings',
}

/** The address a Panels row opens on the phone tier, or null for a panel that
 *  has no page there. A plugin's row opens its page (`pluginHref`). */
export function phoneRoute(row: PanelRow, pluginHref: (id: string) => string): string | null {
  if (row.href !== undefined) return row.href
  const id = row.id
  if (id.startsWith('plugin:')) return pluginHref(id.slice('plugin:'.length))
  return PHONE_ROUTES[id as BasePanelId] ?? null
}

/** The groups narrowed to the rows that have a page on the phone tier. */
export function phoneRows(groups: readonly PanelGroup[], pluginHref: (id: string) => string): PanelGroup[] {
  return groups
    .map((g) => ({ name: g.name, rows: g.rows.filter((r) => phoneRoute(r, pluginHref) !== null) }))
    .filter((g) => g.rows.length > 0)
}
