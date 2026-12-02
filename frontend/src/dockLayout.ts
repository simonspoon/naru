// The dockable panel layout (mesa task 1567, docs/dock.md): which of the six
// panels is where, as a split tree of tab *groups*, plus the machine-local
// store of named layouts the header's switcher flips between.
//
// Pure, like `projectPanes.ts`, so every gesture is testable without a DOM:
// - **A panel appears at most once.** Each leaf of the tree is a *group* (an
//   opaque id) and the group's tab stack lives in a side map, so the split
//   engine in `lib/paneTree.ts` is reused unchanged — it keys only off leaf ids.
// - **A drop is `splitLeafAt`.** An edge drop mints a new group, appends it to
//   the root and splits it in beside the target, the same move
//   `projectPanes.dropTab` makes; a centre drop stacks the panel as a tab.
// - **Closed is not absent.** Closing a panel remembers the spot it left
//   (`lastSpot`), so reopening puts it back beside whatever it sat next to.
// - **The nav is a dock zone too** (mesa task 1574): `nav` is an ordered stack
//   of panels docked into the left navigation, outside the split tree. A panel
//   is in a group *or* in `nav`, never both.

import {
  canonicalize,
  collectLeafIds,
  DEFAULT_RATIO,
  findPathToLeaf,
  newSplitId,
  removeLeaf,
  replaceAtPath,
  splitLeafAt,
  type DropEdge,
  type LeafNode,
  type PaneNode,
  type SplitNode,
} from './lib/paneTree'
import { isKbPath } from './kbFilter'
import { libraryPanelRoute } from './libraryTab'
import { isSettingsPath } from './settingsTab'
import { PLUGIN_ID } from './pluginRoute'
import { projectTabLabel } from './projectTabs'
import type { KeymapAction } from './keymap'

export type BasePanelId = 'main' | 'chat' | 'board' | 'agents' | 'terminal' | 'workflows' | 'watcher' | 'audio' | 'projects' | 'inbox' | 'ambient' | 'kb' | 'workflows-all' | 'library' | 'settings' | 'mic' | 'mark' | 'panels'

/** One agent's detail opened from the Agents panel's card list (naru task
 *  2313): `agent:<pane id>`, the pane id being the one `AgentSidebar` mints
 *  for that card (a job id, a `run:` id or a child pane id). Transient: it is
 *  never in `PANEL_IDS` (so never in the reopen menu or the rail), a close
 *  remembers no spot, and `parseState` drops it, so a reload starts without
 *  it — the old in-panel pane tree was component state too. */
export type AgentPanelId = `agent:${string}`

/** A user-made custom panel (naru task 2613, docs/custom-panels.md):
 *  `panel:<library itemKey>` (`panel:id:7`, `panel:builtin:project-stats`).
 *  Transient exactly like an agent tab: never in `PANEL_IDS`, a close remembers
 *  no spot, and `parseState` drops it, so a reload starts without it. */
export type CustomPanelId = `panel:${string}`

/** A plugin's dock panel (naru task 3024, docs/plugins.md section 5):
 *  `plugin:<manifest id>`, titled by the manifest's `ui.panel.title`. Unlike an
 *  agent tab or a custom panel it is NOT transient: it names a stable installed
 *  thing, so it is in the panels menu, remembers its last spot and survives a
 *  reload. `PANEL_IDS` stays the fixed built-in list; the menu takes the
 *  plugin panels from `GET /api/plugins` (`PluginPanelInfo`), and
 *  `applyPluginPanels` drops a tab whose plugin is gone once that list has
 *  answered (never before: on load the list has not arrived). */
export type PluginPanelId = `plugin:${string}`

/** A project opened as its own tab (naru task 3073, "Project tabs" in
 *  docs/dock.md): `project:<id>`. Transient like an agent tab: never in
 *  `PANEL_IDS`, a close remembers no spot, and `parseState` drops it. Its
 *  `labels` entry is the project's full name; the tab shows it cut to 25
 *  characters (`panelLabel`), the hover title in full (`panelFullLabel`). */
export type ProjectPanelId = `project:${number}`

/** One workflow opened from a Workflows panel (naru task 3091, "Workflow
 *  tabs" in docs/dock.md): `workflow:<id>`. Transient like a project tab:
 *  never in `PANEL_IDS`, a close remembers no spot, and `parseState` drops it.
 *  Its `labels` entry is the workflow's name as it was opened. */
export type WorkflowPanelId = `workflow:${number}`

/** One installed plugin's panel, as the plugin list reports it. */
export type PluginPanelInfo = { id: PluginPanelId; label: string }

/** Panel kinds that may be open more than once (naru task 3071). The kind's
 *  own id is its first instance; each further one is `<kind>:<n>` (n >= 2,
 *  `terminal:2`), titled "<Label> n". Only Terminal opts in so far. */
export const MULTI_INSTANCE_PANELS = ['terminal'] as const satisfies readonly BasePanelId[]
export type MultiInstancePanel = (typeof MULTI_INSTANCE_PANELS)[number]

/** A further instance of a multi-instance kind (naru task 3071). Saved like a
 *  fixed panel (it survives a reload), but a close forgets it: no last spot,
 *  never in the reopen list; the menu offers the kind's next instance instead. */
export type InstancePanelId = `${MultiInstancePanel}:${number}`

export type PanelId = BasePanelId | AgentPanelId | CustomPanelId | PluginPanelId | InstancePanelId | ProjectPanelId | WorkflowPanelId

export const PANEL_IDS: readonly BasePanelId[] = ['main', 'chat', 'board', 'agents', 'terminal', 'workflows', 'watcher', 'audio', 'projects', 'inbox', 'ambient', 'kb', 'workflows-all', 'library', 'settings', 'mic', 'mark', 'panels']

const LABELS: Record<BasePanelId, string> = {
  main: 'Main',
  chat: 'Chat',
  board: 'Whiteboard',
  agents: 'Agents',
  terminal: 'Terminal',
  workflows: 'Workflows',
  watcher: 'Agent watcher',
  audio: 'Audio',
  projects: 'Projects',
  inbox: 'Inbox',
  ambient: 'Ambient',
  kb: 'Knowledge base',
  'workflows-all': 'All workflows',
  library: 'Library',
  settings: 'Settings',
  mic: 'Mic',
  mark: 'Mark',
  panels: 'Panels',
}

/** Hashes that reveal a dock panel on the dock tiers and then put the hash
 *  back (docs/dock.md "Live behaviours"): the panel is not a page there. The
 *  Inbox's three sub-views each reveal the Inbox panel (naru task 3035), on
 *  the sub-view the hash names (`inboxFilterFromPath`). `#/ambient` reveals
 *  the Ambient panel (naru task 3036). `#/kb` and every `#/kb/<note path>`
 *  reveal the Knowledge base panel (naru task 3037), on the note the hash
 *  names (`kbPathFromRoute`). `#/workflows` reveals the All workflows panel
 *  (naru task 3038); a builder (`#/workflows/<id>`) stays a page. Every
 *  `#/library…` route and the retired `#/scripts[/runs/<id>]` reveal the
 *  Library panel (naru task 3039), on the tab or run the hash names
 *  (`libraryPanelRoute`). `#/settings` and every `#/settings/<tab>` reveal
 *  the Settings panel (naru task 3040), on that tab; a project's own
 *  `#/projects/<id>/settings` stays a project tab. */
const PANEL_VERBS: Record<string, BasePanelId> = {
  '/terminal': 'terminal',
  '/agent-watcher': 'watcher',
  '/projects': 'projects',
  '/inbox': 'inbox',
  '/inbox/read': 'inbox',
  '/inbox/archived': 'inbox',
  '/ambient': 'ambient',
  '/workflows': 'workflows-all',
}

/** The panel a hash path reveals on the dock tiers, or null for a page. */
export function panelVerb(path: string): BasePanelId | null {
  if (isKbPath(path)) return 'kb'
  if (libraryPanelRoute(path) !== null) return 'library'
  if (isSettingsPath(path)) return 'settings'
  return Object.hasOwn(PANEL_VERBS, path) ? PANEL_VERBS[path] : null
}

/** An agent tab's label is the one it was opened with (`DockState.labels`). */
export function panelLabel(id: PanelId, state?: DockState): string {
  if (isAgentPanelId(id)) return state?.labels?.[id] ?? 'Agent'
  if (isCustomPanelId(id)) return state?.labels?.[id] ?? 'Panel'
  // The manifest title once the plugin list has answered (`applyPluginPanels`
  // writes it into `labels`); the id until then.
  if (isPluginPanelId(id)) return state?.labels?.[id] ?? id.slice('plugin:'.length)
  if (isInstancePanelId(id)) return `${LABELS[instanceKind(id)]} ${id.slice(id.indexOf(':') + 1)}`
  if (isProjectPanelId(id)) return projectTabLabel(panelFullLabel(id, state))
  if (isWorkflowPanelId(id)) return state?.labels?.[id] ?? `Workflow ${id.slice('workflow:'.length)}`
  return LABELS[id]
}

/** The label uncut: a project tab's full name (its hover title), else
 *  `panelLabel`. */
export function panelFullLabel(id: PanelId, state?: DockState): string {
  if (isProjectPanelId(id)) return state?.labels?.[id] ?? `Project ${id.slice('project:'.length)}`
  return panelLabel(id, state)
}

/** A fixed panel id — what a saved layout may hold. */
export function isPanelId(value: unknown): value is BasePanelId {
  return typeof value === 'string' && (PANEL_IDS as readonly string[]).includes(value)
}

export function isAgentPanelId(value: unknown): value is AgentPanelId {
  return typeof value === 'string' && value.startsWith('agent:') && value.length > 'agent:'.length
}

export function isCustomPanelId(value: unknown): value is CustomPanelId {
  return typeof value === 'string' && value.startsWith('panel:') && value.length > 'panel:'.length
}

export function isPluginPanelId(value: unknown): value is PluginPanelId {
  return typeof value === 'string' && value.startsWith('plugin:') && PLUGIN_ID.test(value.slice('plugin:'.length))
}

export function isInstancePanelId(value: unknown): value is InstancePanelId {
  if (typeof value !== 'string') return false
  const at = value.indexOf(':')
  if (at < 0 || !(MULTI_INSTANCE_PANELS as readonly string[]).includes(value.slice(0, at))) return false
  const n = value.slice(at + 1)
  return /^[1-9]\d*$/.test(n) && Number(n) >= 2
}

export function isProjectPanelId(value: unknown): value is ProjectPanelId {
  return typeof value === 'string' && /^project:[1-9]\d*$/.test(value)
}

export function isWorkflowPanelId(value: unknown): value is WorkflowPanelId {
  return typeof value === 'string' && /^workflow:[1-9]\d*$/.test(value)
}

/** The kind an instance belongs to (`terminal:2` → `terminal`). */
export function instanceKind(id: InstancePanelId): MultiInstancePanel {
  return id.slice(0, id.indexOf(':')) as MultiInstancePanel
}

/** Every open instance of `kind` — the kind's own id included — docked
 *  anywhere, in no particular order. */
export function panelInstances(state: DockState, kind: MultiInstancePanel): (MultiInstancePanel | InstancePanelId)[] {
  const out: (MultiInstancePanel | InstancePanelId)[] = []
  const mine = (t: PanelId) => t === kind || (isInstancePanelId(t) && instanceKind(t) === kind)
  for (const g of Object.values(state.groups)) for (const t of g.tabs) if (mine(t)) out.push(t as MultiInstancePanel | InstancePanelId)
  for (const p of state.nav) if (mine(p)) out.push(p as MultiInstancePanel | InstancePanelId)
  return out
}

/** The id a new instance of `kind` gets: the smallest `<kind>:<n>` (n >= 2)
 *  not docked anywhere. */
export function nextInstanceId(state: DockState, kind: MultiInstancePanel): InstancePanelId {
  const open = new Set<PanelId>(panelInstances(state, kind))
  let n = 2
  while (open.has(`${kind}:${n}`)) n += 1
  return `${kind}:${n}`
}

/** A tab that exists only while open: an agent tab, a custom panel or a
 *  project tab. */
export function isTransientPanelId(value: unknown): value is AgentPanelId | CustomPanelId | ProjectPanelId | WorkflowPanelId {
  return isAgentPanelId(value) || isCustomPanelId(value) || isProjectPanelId(value) || isWorkflowPanelId(value)
}

/** Anything a tab may be dragged as: a fixed panel, an agent tab, a custom
 *  panel or a plugin's panel. */
export function isDockPanelId(value: unknown): value is PanelId {
  return isPanelId(value) || isAgentPanelId(value) || isCustomPanelId(value) || isPluginPanelId(value) || isInstancePanelId(value) || isProjectPanelId(value) || isWorkflowPanelId(value)
}

/** What a saved layout may hold: a fixed panel, a plugin's panel or a further
 *  instance of a multi-instance kind (the other two families are transient). */
function isSavedPanelId(value: unknown): value is BasePanelId | PluginPanelId | InstancePanelId {
  return isPanelId(value) || isPluginPanelId(value) || isInstancePanelId(value)
}

export function pluginPanelId(pluginId: string): PluginPanelId {
  return `plugin:${pluginId}`
}

export function customPanelId(itemKey: string): CustomPanelId {
  return `panel:${itemKey}`
}

export function agentPanelId(paneId: string): AgentPanelId {
  return `agent:${paneId}`
}

export function projectPanelId(projectId: number): ProjectPanelId {
  return `project:${projectId}`
}

export function workflowPanelId(workflowId: number): WorkflowPanelId {
  return `workflow:${workflowId}`
}

// The drag payload a panel tab travels as — its own type so a drag of
// anything else (a file path, a project-pane view tab) is never mistaken for it.
export const PANEL_DRAG_MIME = 'application/x-naru-panel'

export type DockLeaf = LeafNode<'group'>
export type DockRoot = SplitNode<'group'>
export type DockGroup = { tabs: PanelId[]; active: PanelId }
export type DropSpot = DropEdge | 'center'
/** Where a closed panel last sat: beside `anchor`, on `edge` of it (`center` =
 *  stacked in its group), or in the nav zone. */
export type LastSpot = { anchor: PanelId; edge: DropSpot } | { nav: true } | { zone: ZoneId }

/** The three edge zones (naru task 3131, "Edge zones" in docs/dock.md): VS
 *  Code's side bars and panel. Each zone is its own split tree of tab groups
 *  (naru task 3132, `zoneTrees`), outside the centre's tree, its groups kept in
 *  `groups` under ids starting `zone:<side>` (`zoneGroupId`, `zoneOfGroup`) so
 *  every helper that walks groups — close, reopen, the panels menu,
 *  instances, plugins — treats a zoned panel like any other. A zone with no
 *  panel has no group. */
export type ZoneId = 'left' | 'right' | 'bottom'
export const ZONE_IDS: readonly ZoneId[] = ['left', 'right', 'bottom']
/** A zone's fold and its size in px (width for a side, height for the bottom). */
export type ZoneState = { collapsed: boolean; size: number }
export const ZONE_DEFAULT_SIZE: Record<ZoneId, number> = { left: 320, right: 380, bottom: 260 }
export const ZONE_MIN_SIZE = 160
export const ZONE_MAX_SIZE = 1200

export type DockState = {
  tree: DockRoot
  groups: Record<string, DockGroup>
  /** Panels docked into the left navigation, top to bottom (mesa task 1574). */
  nav: PanelId[]
  lastSpot: Partial<Record<PanelId, LastSpot>>
  /** Each edge zone's fold and size (naru task 3131); a missing entry is an
   *  open zone at its default size. */
  zones?: Partial<Record<ZoneId, ZoneState>>
  /** Each edge zone's split tree of groups (naru task 3132). A missing entry
   *  is a row of the zone's groups (`zoneTree`): a 3131-shape layout's one
   *  `zone:<side>` stack. */
  zoneTrees?: Partial<Record<ZoneId, DockRoot>>
  /** The zones the fold-all shortcut folded, which its next press reopens. */
  folded?: ZoneId[]
  /** Each open agent tab's label, set when it was opened (naru task 2313). */
  labels?: Partial<Record<AgentPanelId | CustomPanelId | PluginPanelId | ProjectPanelId | WorkflowPanelId, string>>
}

// --- Building blocks ---------------------------------------------------

function leaf(group: string): DockLeaf {
  return { kind: 'leaf', contentKind: 'group', id: group }
}

function split(orientation: 'row' | 'column', ...kids: [number, PaneNode<'group'>][]): DockRoot {
  return {
    kind: 'split',
    id: newSplitId(),
    orientation,
    children: kids.map(([ratio, node]) => ({ ratio, node })),
  }
}

/** Rescales every split's ratios to sum to their count (proportions kept):
 *  a ratio is a CSS `flex-grow`, and flexbox under-fills when they sum to
 *  less than 1 — `projectPanes.normalizeRatios`'s reason, for this tree type. */
function normalize(root: DockRoot): DockRoot {
  function walk(node: PaneNode<'group'>): PaneNode<'group'> {
    if (node.kind === 'leaf') return node
    const sum = node.children.reduce((s, c) => s + c.ratio, 0)
    const scale = sum > 0 ? node.children.length / sum : 1
    return {
      ...node,
      children: node.children.map((c) => ({ ratio: c.ratio * scale, node: walk(c.node) })),
    }
  }
  return walk(root) as DockRoot
}

/** The id prefix of `zone`'s groups: its first group's whole id when the
 *  zone was one stack (naru task 3131), a split adds `:<n>` (naru task 3132). */
export function zoneGroupId(zone: ZoneId): string {
  return `zone:${zone}`
}

function newZoneGroupId(zone: ZoneId): string {
  return `${zoneGroupId(zone)}:${newSplitId()}`
}

/** The zone a group id names, or null for a group of the centre's tree. */
export function zoneOfGroup(gid: string): ZoneId | null {
  const m = /^zone:(left|right|bottom)(?::|$)/.exec(gid)
  return m === null ? null : (m[1] as ZoneId)
}

/** Which split tree a group lives in: the centre's or a zone's. */
export type TreeKey = 'center' | ZoneId

/** `zone`'s split tree; without a saved one, a row of the zone's groups. */
export function zoneTree(state: DockState, zone: ZoneId): DockRoot {
  const saved = state.zoneTrees?.[zone]
  if (saved !== undefined) return saved
  const ids = Object.keys(state.groups).filter((g) => zoneOfGroup(g) === zone)
  return { kind: 'split', id: `zone-${zone}`, orientation: 'row', children: ids.map((g) => ({ ratio: DEFAULT_RATIO, node: leaf(g) })) }
}

export function treeOf(state: DockState, key: TreeKey): DockRoot {
  return key === 'center' ? state.tree : zoneTree(state, key)
}

function withTree(state: DockState, key: TreeKey, tree: DockRoot): DockState {
  return key === 'center' ? { ...state, tree } : { ...state, zoneTrees: { ...state.zoneTrees, [key]: tree } }
}

/** The panels docked in `zone`: each group's tabs in order, groups in tree order. */
export function zonePanels(state: DockState, zone: ZoneId): PanelId[] {
  return collectLeafIds(zoneTree(state, zone)).flatMap((g) => state.groups[g]?.tabs ?? [])
}

export function zoneState(state: DockState, zone: ZoneId): ZoneState {
  return state.zones?.[zone] ?? { collapsed: false, size: ZONE_DEFAULT_SIZE[zone] }
}

/** The zone `panel` is docked in, or null. */
export function zoneOf(state: DockState, panel: PanelId): ZoneId | null {
  const g = groupOf(state, panel)
  return g === null ? null : zoneOfGroup(g)
}

/** A zone is open when it holds a panel and is not folded to its strip. */
export function zoneOpen(state: DockState, zone: ZoneId): boolean {
  return zonePanels(state, zone).length > 0 && !zoneState(state, zone).collapsed
}

function withZone(state: DockState, zone: ZoneId, patch: Partial<ZoneState>): DockState {
  const cur = zoneState(state, zone)
  const next = { ...cur, ...patch }
  if (next.collapsed === cur.collapsed && next.size === cur.size) return state
  return { ...state, zones: { ...state.zones, [zone]: next } }
}

/** Unfolds the zone `panel` sits in, if it is folded: what a reveal does. */
function unfoldFor(state: DockState, panel: PanelId): DockState {
  const z = zoneOf(state, panel)
  return z === null ? state : withZone(state, z, { collapsed: false })
}

/** Folds or unfolds one zone (its shortcut or its strip's toggle). An empty
 *  zone has nothing to show and stays as it is. */
export function toggleZone(state: DockState, zone: ZoneId): DockState {
  if (zonePanels(state, zone).length === 0) return state
  return withZone(state, zone, { collapsed: !zoneState(state, zone).collapsed })
}

/** A zone strip's icon: unfolds the zone with `panel` in front; clicking the
 *  front panel of an open zone folds it (VS Code's activity bar). */
export function zoneIconClick(state: DockState, zone: ZoneId, panel: PanelId): DockState {
  const gid = groupOf(state, panel)
  if (gid === null || zoneOfGroup(gid) !== zone) return state
  const g = state.groups[gid]
  if (!zoneState(state, zone).collapsed && g.active === panel) return withZone(state, zone, { collapsed: true })
  return withZone(activateTab(state, gid, panel), zone, { collapsed: false })
}

/** The fold-all shortcut: folds every open zone, remembering which, so the
 *  next press puts exactly those back (full-screen content and back). */
export function foldAll(state: DockState): DockState {
  const open = ZONE_IDS.filter((z) => zoneOpen(state, z))
  if (open.length > 0) {
    let next = state
    for (const z of open) next = withZone(next, z, { collapsed: true })
    return { ...next, folded: open }
  }
  const back = (state.folded ?? []).filter((z) => zonePanels(state, z).length > 0)
  if (back.length === 0) return state.folded?.length ? { ...state, folded: [] } : state
  let next = state
  for (const z of back) next = withZone(next, z, { collapsed: false })
  return { ...next, folded: [] }
}

/** A zone divider drag: the size clamped to [ZONE_MIN_SIZE, ZONE_MAX_SIZE]. */
export function setZoneSize(state: DockState, zone: ZoneId, size: number): DockState {
  return withZone(state, zone, { size: Math.round(Math.min(ZONE_MAX_SIZE, Math.max(ZONE_MIN_SIZE, size))) })
}

/** The centre's guaranteed size (naru task 3133): open zones shrink on screen
 *  before it does. */
export const CENTER_MIN_WIDTH = 240
export const CENTER_MIN_HEIGHT = 160
/** One Arrow key press on a zone edge or a split divider, in px. */
export const RESIZE_STEP_PX = 16

/** The px the centre and the open zones share on each axis: the dock minus
 *  its gaps and any folded or empty zone's strip. */
export type ZoneRoom = { width: number; height: number }

/**
 * The open zones' sizes as displayed (`sizes` holds only the open ones): the
 * side zones shrink in proportion, and the bottom zone alone, until the centre
 * keeps `CENTER_MIN_WIDTH` x `CENTER_MIN_HEIGHT`. The saved sizes are not
 * touched, so more room shows them again.
 */
export function fitZones(sizes: Partial<Record<ZoneId, number>>, room: ZoneRoom): Partial<Record<ZoneId, number>> {
  const out = { ...sizes }
  const sideRoom = Math.max(0, room.width - CENTER_MIN_WIDTH)
  const side = (sizes.left ?? 0) + (sizes.right ?? 0)
  if (side > sideRoom) {
    const k = sideRoom / side
    if (sizes.left !== undefined) out.left = Math.floor(sizes.left * k)
    if (sizes.right !== undefined) out.right = Math.floor(sizes.right * k)
  }
  if (sizes.bottom !== undefined) out.bottom = Math.min(sizes.bottom, Math.max(0, Math.floor(room.height - CENTER_MIN_HEIGHT)))
  return out
}

/** The largest size `zone` may be resized to with the other zones at their
 *  displayed sizes (`fitZones`) and the centre at its minimum. */
export function zoneMaxSize(zone: ZoneId, shown: Partial<Record<ZoneId, number>>, room: ZoneRoom): number {
  if (zone === 'bottom') return Math.max(0, room.height - CENTER_MIN_HEIGHT)
  return Math.max(0, room.width - CENTER_MIN_WIDTH - (shown[zone === 'left' ? 'right' : 'left'] ?? 0))
}

/**
 * `panel` dropped on `zone` (its strip, or a reopen into it) at `index`
 * (default: the end) of the zone's first group, in front, the zone unfolded;
 * an empty zone gets a one-group tree. The panel leaves wherever it was;
 * moving within that group reorders.
 */
export function dockToZone(state: DockState, panel: PanelId, zone: ZoneId, index?: number): DockState {
  const spotLeft = spotOf(state, panel)
  const base = withoutPanel(state, panel)
  const tree = zoneTree(base, zone)
  const first = collectLeafIds(tree)[0]
  const gid = first ?? newZoneGroupId(zone)
  const tabs = [...(base.groups[gid]?.tabs ?? [])]
  const was = state.groups[gid]?.tabs.indexOf(panel) ?? -1
  const want = index === undefined ? tabs.length : was !== -1 && was < index ? index - 1 : index
  tabs.splice(Math.max(0, Math.min(want, tabs.length)), 0, panel)
  const sameZone = spotLeft !== undefined && 'zone' in spotLeft && spotLeft.zone === zone
  const lastSpot = spotLeft && !sameZone ? { ...base.lastSpot, [panel]: spotLeft } : base.lastSpot
  const next: DockState = { ...base, lastSpot, groups: { ...base.groups, [gid]: { tabs, active: panel } }, tree: normalize(base.tree) }
  return withZone(withTree(next, zone, first === undefined ? split('row', [DEFAULT_RATIO, leaf(gid)]) : tree), zone, { collapsed: false })
}

/** `panel` dropped on an empty centre (every split-tree group gone, the
 *  zones holding the rest): it becomes the centre's one group. */
export function dockToCenter(state: DockState, panel: PanelId): DockState {
  const spotLeft = spotOf(state, panel)
  const base = withoutPanel(state, panel)
  const lastSpot = spotLeft ? { ...base.lastSpot, [panel]: spotLeft } : base.lastSpot
  return appendAtRight({ ...base, lastSpot, tree: normalize(base.tree) }, panel)
}

export function groupOf(state: DockState, panel: PanelId): string | null {
  for (const [id, g] of Object.entries(state.groups)) if (g.tabs.includes(panel)) return id
  return null
}

/** Docked in the nav zone. */
export function inNav(state: DockState, panel: PanelId): boolean {
  return state.nav.includes(panel)
}

/** In the nav zone, or the front tab of its group — what the user can see.
 *  A collapsed nav mounts nothing but its rail, so a panel docked in it
 *  is visible only while the nav is expanded. */
export function isVisible(state: DockState, panel: PanelId, navCollapsed = false): boolean {
  if (inNav(state, panel)) return !navCollapsed
  const g = groupOf(state, panel)
  if (g === null || state.groups[g].active !== panel) return false
  // A folded zone shows only its strip (naru task 3131).
  const z = zoneOfGroup(g)
  return z === null || !zoneState(state, z).collapsed
}

/** Panels docked nowhere: what the reopen menu lists. The built-ins, then the
 *  installed plugins' panels (`plugins`, from `GET /api/plugins`). A further
 *  instance is never closed-but-listed: see `newInstancePanels`. */
export function closedPanels(state: DockState, plugins: readonly PluginPanelInfo[] = []): PanelId[] {
  const all: PanelId[] = [...PANEL_IDS, ...plugins.map((p) => p.id)]
  return all.filter((p) => groupOf(state, p) === null && !inNav(state, p))
}

/** What the panels menu offers beside the closed panels (naru task 3071): for
 *  each multi-instance kind that is already open, its next instance — a new
 *  one, never a reopened one. A closed kind is in `closedPanels` instead. */
export function newInstancePanels(state: DockState): InstancePanelId[] {
  return MULTI_INSTANCE_PANELS.filter((k) => groupOf(state, k) !== null || inNav(state, k)).map((k) => nextInstanceId(state, k))
}

export type PanelEntry = { id: BasePanelId; label: string; where: 'nav' | 'dock' | 'closed'; open: boolean }

/** The nav's Panels list: every panel, where it sits, and whether it is
 *  showing (a background tab is docked but not open). */
export function panelEntries(state: DockState, navCollapsed = false): PanelEntry[] {
  return PANEL_IDS.map((id) => ({
    id,
    label: LABELS[id],
    where: inNav(state, id) ? 'nav' : groupOf(state, id) !== null ? 'dock' : 'closed',
    open: isVisible(state, id, navCollapsed),
  }))
}

/** Each built-in panel's icon: the nav rail's, and a zone strip's. */
export const RAIL_GLYPH: Record<BasePanelId, string> = {
  main: '▦',
  chat: '✎',
  board: '◧',
  agents: '◎',
  terminal: '›_',
  workflows: '◇',
  watcher: '◔',
  audio: '♪',
  projects: '☰',
  // Never drawn: the rail's ✉ Inbox link stands for this panel (naru task 3035).
  inbox: '✉',
  ambient: '≋',
  kb: '❖',
  'workflows-all': '◈',
  library: '▤',
  settings: '⚙',
  mic: '◉',
  mark: '✺',
  panels: '☷',
}

/** The keymap action that folds each zone (naru task 3131). */
export const ZONE_ACTION: Record<ZoneId, KeymapAction> = {
  left: 'dock-left',
  right: 'dock-right',
  bottom: 'dock-bottom',
}

/** `fn` applied unless it would take a locked panel (a board holding unsent
 *  ink) off screen: a fold must not hide the board mid-stroke. */
export function guardLocked(locked: ReadonlySet<PanelId>, fn: (s: DockState) => DockState) {
  return (s: DockState) => {
    const next = fn(s)
    for (const p of locked) if (isVisible(s, p) && !isVisible(next, p)) return s
    return next
  }
}

// --- Gestures ----------------------------------------------------------

function withoutPanel(state: DockState, panel: PanelId): DockState {
  if (inNav(state, panel)) return { ...state, nav: state.nav.filter((p) => p !== panel) }
  const gid = groupOf(state, panel)
  if (gid === null) return state
  const g = state.groups[gid]
  const tabs = g.tabs.filter((t) => t !== panel)
  const groups = { ...state.groups }
  if (tabs.length === 0) {
    delete groups[gid]
    const key = zoneOfGroup(gid) ?? 'center'
    return withTree({ ...state, groups }, key, normalize(removeLeaf(treeOf(state, key), gid)))
  }
  groups[gid] = { tabs, active: g.active === panel ? tabs[Math.min(g.tabs.indexOf(panel), tabs.length - 1)] : g.active }
  return { ...state, groups }
}

/** Where `panel` sits now, so a later reopen can put it back. */
function spotOf(state: DockState, panel: PanelId): LastSpot | undefined {
  if (inNav(state, panel)) return { nav: true }
  const gid = groupOf(state, panel)
  if (gid === null) return undefined
  const zone = zoneOfGroup(gid)
  if (zone !== null) return { zone }
  // An anchor is a fixed panel: an agent tab is transient (naru task 2313), so
  // a spot beside one would be lost with it.
  const active = state.groups[gid].active
  const mates = state.groups[gid].tabs.filter((t) => t !== panel && isPanelId(t))
  if (mates.length > 0) return { anchor: active !== panel && isPanelId(active) ? active : mates[0], edge: 'center' }
  const path = findPathToLeaf(state.tree, gid)
  if (path === null) return undefined
  let parent: SplitNode<'group'> = state.tree
  for (const i of path.slice(0, -1)) parent = parent.children[i].node as SplitNode<'group'>
  const i = path[path.length - 1]
  const neighborIdx = i + 1 < parent.children.length ? i + 1 : i - 1
  if (neighborIdx < 0) return undefined
  const first = (n: PaneNode<'group'>): string => (n.kind === 'leaf' ? n.id : first(n.children[0].node))
  const ng = state.groups[first(parent.children[neighborIdx].node)]
  if (!ng) return undefined
  const anchor = isPanelId(ng.active) ? ng.active : ng.tabs.find(isPanelId)
  if (anchor === undefined) return undefined
  const after = neighborIdx > i // the neighbour is after us, so we were before it
  const edge: DropEdge = parent.orientation === 'row' ? (after ? 'left' : 'right') : after ? 'top' : 'bottom'
  return { anchor, edge }
}

/** Appends a fresh one-panel group at the root's right edge. */
function appendAtRight(state: DockState, panel: PanelId): DockState {
  const gid = newSplitId()
  const groups = { ...state.groups, [gid]: { tabs: [panel], active: panel } }
  if (state.tree.children.length === 0) {
    return { ...state, groups, tree: split('row', [DEFAULT_RATIO, leaf(gid)]) }
  }
  const tree = canonicalize(split('row', [3, state.tree], [1, leaf(gid)])) as DockRoot
  return { ...state, groups, tree: normalize(tree) }
}

/**
 * `panel` dropped on the group `target`: centre stacks it as that group's
 * front tab, an edge splits `target` with a new group holding it. The panel
 * leaves wherever it was (open or not); a group it empties is pruned.
 */
export function dropPanel(state: DockState, panel: PanelId, target: string, spot: DropSpot): DockState {
  if (state.groups[target] === undefined) return state
  const from = groupOf(state, panel)
  // Onto its own group: stacking is a no-op, and splitting a lone tab off
  // itself has nothing to split.
  if (from === target && (spot === 'center' || state.groups[target].tabs.length === 1)) {
    return activateTab(state, target, panel)
  }
  const spotLeft = spotOf(state, panel)
  const base = withoutPanel(state, panel)
  const lastSpot = spotLeft ? { ...base.lastSpot, [panel]: spotLeft } : base.lastSpot
  if (spot === 'center') {
    const g = base.groups[target]
    return { ...base, lastSpot, groups: { ...base.groups, [target]: { tabs: [...g.tabs, panel], active: panel } } }
  }
  // The split happens in the target's own tree: the centre's or a zone's
  // (naru task 3132), whose groups keep the zone's id prefix.
  const key = zoneOfGroup(target) ?? 'center'
  const gid = key === 'center' ? newSplitId() : newZoneGroupId(key)
  const withLeaf = replaceAtPath(treeOf(base, key), [], (n) => ({
    ...n,
    children: [...n.children, { ratio: DEFAULT_RATIO, node: leaf(gid) }],
  }))
  const next: DockState = { ...base, lastSpot, groups: { ...base.groups, [gid]: { tabs: [panel], active: panel } } }
  const from2 = findPathToLeaf(withLeaf, gid)
  const to = findPathToLeaf(withLeaf, target)
  if (from2 === null || to === null) return withTree(next, key, withLeaf)
  return withTree(next, key, normalize(splitLeafAt(withLeaf, from2, to, spot)))
}

/** `panel` dropped into the nav zone at `index` (before the item now there;
 *  default: the bottom). The panel leaves wherever it was; moving within the
 *  zone reorders. May leave the tree with no group at all: a layout whose only
 *  docked panels are in the nav is valid (`parseState` keeps it). */
export function dockToNav(state: DockState, panel: PanelId, index?: number): DockState {
  const spotLeft = spotOf(state, panel)
  const base = withoutPanel(state, panel)
  const nav = [...base.nav]
  // `index` counts the list as the person saw it, panel included.
  const was = state.nav.indexOf(panel)
  const want = index === undefined ? nav.length : was !== -1 && was < index ? index - 1 : index
  const at = Math.max(0, Math.min(want, nav.length))
  nav.splice(at, 0, panel)
  const lastSpot = spotLeft && !('nav' in spotLeft) ? { ...base.lastSpot, [panel]: spotLeft } : base.lastSpot
  return { ...base, nav, lastSpot, tree: normalize(base.tree) }
}

export function closePanel(state: DockState, panel: PanelId): DockState {
  // A further instance (naru task 3071) is forgotten on close like a transient
  // tab: the menu opens a fresh one rather than reopening it.
  if (isTransientPanelId(panel) || isInstancePanelId(panel)) {
    if (groupOf(state, panel) === null && !inNav(state, panel)) return state
    const gid = groupOf(state, panel)
    let next = withoutPanel(state, panel)
    // A closed agent tab hands the front back toward the Agents tab it opened
    // beside, rather than to whatever came after it.
    const g = gid !== null ? state.groups[gid] : undefined
    const left = g && g.active === panel ? g.tabs[g.tabs.indexOf(panel) - 1] : undefined
    if (gid !== null && left !== undefined && next.groups[gid]) next = activateTab(next, gid, left)
    const labels = { ...next.labels }
    if (isTransientPanelId(panel)) delete labels[panel]
    // A drag may have left it a spot (`dropPanel`, `dockToNav`); it has none.
    const lastSpot = { ...next.lastSpot }
    delete lastSpot[panel]
    return { ...next, tree: normalize(next.tree), labels, lastSpot }
  }
  const spot = spotOf(state, panel)
  if (spot === undefined && groupOf(state, panel) === null) return state
  const next = withoutPanel(state, panel)
  return {
    ...next,
    tree: normalize(next.tree),
    lastSpot: spot ? { ...next.lastSpot, [panel]: spot } : next.lastSpot,
  }
}

export function activateTab(state: DockState, group: string, panel: PanelId): DockState {
  const g = state.groups[group]
  if (!g || !g.tabs.includes(panel) || g.active === panel) return state
  return { ...state, groups: { ...state.groups, [group]: { ...g, active: panel } } }
}

/**
 * Brings `panel` on screen: front tab if it is already docked, else reopened
 * where it last sat (beside the panel it was next to, if that one is open),
 * else on the root's right. Returns the same object when nothing changes, so
 * a caller can reveal on every event without re-rendering.
 */
export function revealPanel(state: DockState, panel: PanelId): DockState {
  if (inNav(state, panel)) return state
  const gid = groupOf(state, panel)
  if (gid !== null) return unfoldFor(activateTab(state, gid, panel), panel)
  const spot = state.lastSpot[panel]
  if (spot && 'nav' in spot) return dockToNav(state, panel)
  if (spot && 'zone' in spot) return dockToZone(state, panel, spot.zone)
  const anchorGroup = spot && 'anchor' in spot ? groupOf(state, spot.anchor) : null
  if (spot && 'anchor' in spot && anchorGroup !== null) return dropPanel(state, panel, anchorGroup, spot.edge)
  return appendAtRight(state, panel)
}

/**
 * Opens an agent tab (naru task 2313), or brings it to the front when it is
 * already docked — clicking a card twice never makes a duplicate. A new tab
 * joins `anchor`'s group (the Agents panel's), right after it and any agent
 * tabs already beside it; with the anchor in the nav or closed it goes on the
 * root's right.
 */
export function openAgentPanel(state: DockState, panel: AgentPanelId, label: string, anchor: PanelId = 'agents'): DockState {
  if (inNav(state, panel) || groupOf(state, panel) !== null) return revealPanel(state, panel)
  const labels = { ...state.labels, [panel]: label }
  const gid = groupOf(state, anchor)
  if (gid === null) return { ...appendAtRight(state, panel), labels }
  const g = state.groups[gid]
  let at = g.tabs.indexOf(anchor) + 1
  while (at < g.tabs.length && isAgentPanelId(g.tabs[at])) at += 1
  const tabs = [...g.tabs.slice(0, at), panel, ...g.tabs.slice(at)]
  return unfoldFor({ ...state, labels, groups: { ...state.groups, [gid]: { tabs, active: panel } } }, panel)
}

/**
 * Opens a custom panel tab (naru task 2613), or brings it to the front when it
 * is already docked. A new one goes on the root's right, like an agent tab
 * whose anchor is closed.
 */
export function openCustomPanel(state: DockState, panel: CustomPanelId, label: string): DockState {
  if (inNav(state, panel) || groupOf(state, panel) !== null) return revealPanel(state, panel)
  return { ...appendAtRight(state, panel), labels: { ...state.labels, [panel]: label } }
}

/**
 * Opens a project tab (naru task 3073), or brings it to the front when it is
 * already docked — opening a project twice never makes a duplicate. A new tab
 * joins `anchor`'s group (Main's), right after it and any project tabs
 * already beside it; with the anchor in the nav or closed it goes on the
 * root's right. `name` is the project's full name.
 */
export function openProjectPanel(state: DockState, panel: ProjectPanelId, name: string, anchor: PanelId = 'main'): DockState {
  if (inNav(state, panel) || groupOf(state, panel) !== null) return revealPanel(state, panel)
  const labels = { ...state.labels, [panel]: name }
  const gid = groupOf(state, anchor)
  if (gid === null) return { ...appendAtRight(state, panel), labels }
  const g = state.groups[gid]
  let at = g.tabs.indexOf(anchor) + 1
  while (at < g.tabs.length && isProjectPanelId(g.tabs[at])) at += 1
  const tabs = [...g.tabs.slice(0, at), panel, ...g.tabs.slice(at)]
  return unfoldFor({ ...state, labels, groups: { ...state.groups, [gid]: { tabs, active: panel } } }, panel)
}

/**
 * Opens a workflow tab (naru task 3091), or brings it to the front when it is
 * already docked — opening a workflow twice never makes a duplicate. A new tab
 * joins `anchor`'s group (the Workflows panel it was opened from), right after
 * it and any workflow tabs already beside it; with the anchor in the nav or
 * closed it goes on the root's right. `name` is the workflow's name.
 */
export function openWorkflowPanel(state: DockState, panel: WorkflowPanelId, name: string, anchor: PanelId): DockState {
  if (inNav(state, panel) || groupOf(state, panel) !== null) return revealPanel(state, panel)
  const labels = { ...state.labels, [panel]: name }
  const gid = groupOf(state, anchor)
  if (gid === null) return { ...appendAtRight(state, panel), labels }
  const g = state.groups[gid]
  let at = g.tabs.indexOf(anchor) + 1
  while (at < g.tabs.length && isWorkflowPanelId(g.tabs[at])) at += 1
  const tabs = [...g.tabs.slice(0, at), panel, ...g.tabs.slice(at)]
  return unfoldFor({ ...state, labels, groups: { ...state.groups, [gid]: { tabs, active: panel } } }, panel)
}

/** The workflow tabs docked anywhere, in no particular order. */
export function workflowPanels(state: DockState): WorkflowPanelId[] {
  const out: WorkflowPanelId[] = []
  for (const g of Object.values(state.groups)) for (const t of g.tabs) if (isWorkflowPanelId(t)) out.push(t)
  for (const p of state.nav) if (isWorkflowPanelId(p)) out.push(p)
  return out
}

/** The project tabs docked anywhere, in no particular order. */
export function projectPanels(state: DockState): ProjectPanelId[] {
  const out: ProjectPanelId[] = []
  for (const g of Object.values(state.groups)) for (const t of g.tabs) if (isProjectPanelId(t)) out.push(t)
  for (const p of state.nav) if (isProjectPanelId(p)) out.push(p)
  return out
}

/** Each open project tab's label set to its project's current name (a rename
 *  follows). Returns the same object when nothing changes, so it can run on
 *  every poll. */
export function applyProjectNames(state: DockState, projects: readonly { id: number; name: string }[]): DockState {
  const names = new Map(projects.map((p) => [projectPanelId(p.id), p.name]))
  let labels: DockState['labels'] | null = null
  for (const id of projectPanels(state)) {
    const name = names.get(id)
    if (name === undefined || state.labels?.[id] === name) continue
    labels = { ...(labels ?? state.labels), [id]: name }
  }
  return labels === null ? state : { ...state, labels }
}

/** The custom panel tabs docked anywhere, in no particular order. */
export function customPanels(state: DockState): CustomPanelId[] {
  const out: CustomPanelId[] = []
  for (const g of Object.values(state.groups)) for (const t of g.tabs) if (isCustomPanelId(t)) out.push(t)
  for (const p of state.nav) if (isCustomPanelId(p)) out.push(p)
  return out
}

/** The plugin panel tabs docked anywhere, in no particular order. */
export function pluginPanels(state: DockState): PluginPanelId[] {
  const out: PluginPanelId[] = []
  for (const g of Object.values(state.groups)) for (const t of g.tabs) if (isPluginPanelId(t)) out.push(t)
  for (const p of state.nav) if (isPluginPanelId(p)) out.push(p)
  return out
}

/**
 * Brings the layout in line with the installed plugins, once `GET /api/plugins`
 * has answered: a docked or remembered `plugin:<id>` whose plugin is gone is
 * dropped (tab, nav entry, last spot), and each live plugin's panel title is
 * written into `labels` for `panelLabel`. Returns the same object when nothing
 * changes, so it can run on every poll.
 */
export function applyPluginPanels(
  state: DockState,
  plugins: readonly PluginPanelInfo[],
  // Every plugin the list names, with or without a panel: an invalid plugin
  // has no `ui` but is not gone, and keeps its tab for when it is fixed.
  present: readonly string[] = plugins.map((p) => p.id),
): DockState {
  const live = new Map<string, string>(plugins.map((p) => [p.id, p.label]))
  const kept = new Set<string>(present)
  let next = state
  for (const p of pluginPanels(state)) {
    if (kept.has(p)) continue
    const without = withoutPanel(next, p)
    next = { ...without, tree: normalize(without.tree) }
  }
  const lastSpot = { ...next.lastSpot }
  let spotsChanged = false
  for (const k of Object.keys(lastSpot)) {
    if (isPluginPanelId(k) && !kept.has(k)) {
      delete lastSpot[k]
      spotsChanged = true
    }
  }
  const labels = { ...next.labels }
  let labelsChanged = false
  for (const k of Object.keys(labels) as (keyof typeof labels)[]) {
    if (isPluginPanelId(k) && !kept.has(k)) {
      delete labels[k]
      labelsChanged = true
    }
  }
  for (const [id, label] of live) {
    if (labels[id as PluginPanelId] !== label) {
      labels[id as PluginPanelId] = label
      labelsChanged = true
    }
  }
  if (!spotsChanged && !labelsChanged) return next
  return { ...next, ...(spotsChanged ? { lastSpot } : {}), ...(labelsChanged ? { labels } : {}) }
}

/** `applyPluginPanels` across every saved layout, so a layout switched to later
 *  is already clean. The same store object when nothing changes. */
export function applyPluginPanelsToStore(
  store: DockStore,
  plugins: readonly PluginPanelInfo[],
  present?: readonly string[],
): DockStore {
  let changed = false
  const layouts = store.layouts.map((l) => {
    const state = applyPluginPanels(l.state, plugins, present)
    if (state === l.state) return l
    changed = true
    return { ...l, state }
  })
  return changed ? { ...store, layouts } : store
}

/** The agent tabs docked anywhere, in no particular order. */
export function agentPanels(state: DockState): AgentPanelId[] {
  const out: AgentPanelId[] = []
  for (const g of Object.values(state.groups)) for (const t of g.tabs) if (isAgentPanelId(t)) out.push(t)
  for (const p of state.nav) if (isAgentPanelId(p)) out.push(p)
  return out
}

/** Whether `revealPanel` would *change* anything by putting a closed `panel`
 *  back into the nav zone (its last spot). A programmatic reveal of a panel
 *  that is already docked changes nothing, so it must not re-expand a nav the
 *  person collapsed; only this case does. */
export function revealLandsInNav(state: DockState, panel: PanelId): boolean {
  if (inNav(state, panel) || groupOf(state, panel) !== null) return false
  const spot = state.lastSpot[panel]
  return spot !== undefined && 'nav' in spot
}

/** Whether revealing `panel` must expand a collapsed nav: only when it would
 *  otherwise stay hidden there — a panel docked in the nav, or closed
 *  with the nav as its last spot. Any other reveal (a board push, a route
 *  change) leaves the person's collapse alone; once expanded, later reveals
 *  find the panel visible and change nothing. */
export function revealNeedsNav(state: DockState, panel: PanelId, navCollapsed: boolean): boolean {
  return navCollapsed && (inNav(state, panel) || revealLandsInNav(state, panel))
}

/** Where a dragged panel lands in the nav zone: the index of the first item
 *  whose vertical midpoint is below `y`, else the end. */
export function navDropIndex(items: { top: number; height: number }[], y: number): number {
  for (let i = 0; i < items.length; i++) if (y < items[i].top + items[i].height / 2) return i
  return items.length
}

/** Writes every child ratio of the split at `path` of tree `key` (a divider
 *  drag; a zone's divider names its zone). */
export function setRatios(state: DockState, path: number[], ratios: number[], key: TreeKey = 'center'): DockState {
  return withTree(
    state,
    key,
    replaceAtPath(treeOf(state, key), path, (n) => ({
      ...n,
      children: n.children.map((c, i) => ({ ...c, ratio: ratios[i] ?? c.ratio })),
    })),
  )
}

// --- Presets -----------------------------------------------------------

function group(...tabs: PanelId[]): DockGroup {
  return { tabs, active: tabs[0] }
}

/** The Mic panel (naru task 3078) starts closed and first opens above Chat. */
function make(tree: DockRoot, groups: Record<string, DockGroup>, nav: PanelId[] = []): DockState {
  return { tree, groups, nav, lastSpot: { mic: { anchor: 'chat', edge: 'top' } } }
}

export const PRESETS: Record<string, { name: string; make: () => DockState }> = {
  // The mockup: main over a stack of agents/terminal, the board, the chat.
  talk: {
    name: 'Talk',
    make: () =>
      make(
        split(
          'row',
          [3, split('column', [2, leaf('g-main')], [1, leaf('g-work')])],
          [1.6, leaf('g-board')],
          [1.4, leaf('g-chat')],
        ),
        { 'g-main': group('main'), 'g-work': group('agents', 'terminal'), 'g-board': group('board'), 'g-chat': group('chat') },
      ),
  },
  review: {
    name: 'Review',
    make: () =>
      make(
        split('row', [1.5, leaf('g-main')], [1, split('column', [1, leaf('g-board')], [1, leaf('g-chat')])]),
        { 'g-main': group('main'), 'g-board': group('board'), 'g-chat': group('chat') },
      ),
  },
  build: {
    name: 'Build',
    make: () =>
      make(
        split(
          'row',
          [2, leaf('g-main')],
          [1.2, split('column', [1, leaf('g-agents')], [1, leaf('g-terminal')])],
          [1, leaf('g-chat')],
        ),
        { 'g-main': group('main'), 'g-agents': group('agents'), 'g-terminal': group('terminal'), 'g-chat': group('chat') },
      ),
  },
  // The edge-zone layout (naru task 3131, the dock-panels mockup): the page
  // alone in the centre, Agents in the right zone, the conversation, the
  // whiteboard and the terminal stacked in the bottom zone, the left zone empty.
  dock: {
    name: 'Dock',
    make: () => ({
      tree: split('row', [1, leaf('g-main')]),
      groups: {
        'g-main': group('main'),
        [zoneGroupId('right')]: group('agents'),
        [zoneGroupId('bottom')]: group('chat', 'board', 'terminal'),
      },
      zoneTrees: {
        left: split('row'),
        right: split('row', [1, leaf(zoneGroupId('right'))]),
        bottom: split('row', [1, leaf(zoneGroupId('bottom'))]),
      },
      nav: [],
      // Mic joins the conversation's zone.
      lastSpot: { mic: { zone: 'bottom' } },
    }),
  },
}

export const DEFAULT_LAYOUT_ID = 'dock'

// --- Persistence -------------------------------------------------------

export type SavedLayout = { id: string; name: string; builtin: boolean; state: DockState }
export type DockStore = { v: 3; active: string; layouts: SavedLayout[] }

export const DOCK_STORAGE_KEY = 'naru-dock-layouts'

function isObj(v: unknown): v is Record<string, unknown> {
  return v !== null && typeof v === 'object' && !Array.isArray(v)
}

function parseNode(raw: unknown): PaneNode<'group'> | null {
  if (!isObj(raw)) return null
  if (raw.kind === 'leaf') return typeof raw.id === 'string' ? leaf(raw.id) : null
  if (raw.kind !== 'split') return null
  if (raw.orientation !== 'row' && raw.orientation !== 'column') return null
  if (!Array.isArray(raw.children)) return null
  const children: { ratio: number; node: PaneNode<'group'> }[] = []
  for (const c of raw.children) {
    if (!isObj(c)) return null
    const node = parseNode(c.node)
    if (node === null) return null
    children.push({ ratio: typeof c.ratio === 'number' && c.ratio > 0 ? c.ratio : DEFAULT_RATIO, node })
  }
  return {
    kind: 'split',
    id: typeof raw.id === 'string' ? raw.id : newSplitId(),
    orientation: raw.orientation,
    children,
  }
}

/**
 * The Diagrams panel became Workflows (mesa task 1607). A layout saved before
 * that names `diagrams` in a group's tabs, its `active`, the nav list and a
 * `lastSpot`; each is renamed so the panel keeps its place, rather than being
 * dropped as an unknown id. A layout that already holds `workflows` keeps it
 * (the unknown duplicate is dropped by the id filter, never double-docked).
 */
function renameLegacyPanels(raw: unknown): unknown {
  if (!isObj(raw)) return raw
  const id = (p: unknown) => (p === 'diagrams' ? 'workflows' : p)
  const list = (v: unknown) => (Array.isArray(v) ? v.map(id) : v)
  const out: Record<string, unknown> = { ...raw }
  if (isObj(raw.groups)) {
    out.groups = Object.fromEntries(
      Object.entries(raw.groups).map(([gid, g]) => [
        gid,
        isObj(g) ? { ...g, tabs: list(g.tabs), active: id(g.active) } : g,
      ]),
    )
  }
  if (Array.isArray(raw.nav)) out.nav = list(raw.nav)
  if (isObj(raw.lastSpot)) {
    out.lastSpot = Object.fromEntries(
      Object.entries(raw.lastSpot).map(([p, s]) => [
        id(p),
        isObj(s) && 'anchor' in s ? { ...s, anchor: id(s.anchor) } : s,
      ]),
    )
  }
  return out
}

/**
 * Total: unknown panel ids are dropped, a panel in two groups (or a group
 * named twice in the tree) rejects the whole state, and anything that leaves
 * no panel docked is `null` — the caller falls back to a preset, never to an
 * empty layout.
 */
export function parseState(raw0: unknown): DockState | null {
  const raw = renameLegacyPanels(raw0)
  if (!isObj(raw) || !isObj(raw.groups)) return null
  const tree0 = parseNode(raw.tree)
  if (tree0 === null || tree0.kind !== 'split') return null
  const groups: Record<string, DockGroup> = {}
  const seen = new Set<PanelId>()
  for (const [gid, g] of Object.entries(raw.groups)) {
    if (!isObj(g) || !Array.isArray(g.tabs)) return null
    const tabs = g.tabs.filter(isSavedPanelId)
    for (const t of tabs) {
      if (seen.has(t)) return null
      seen.add(t)
    }
    if (tabs.length === 0) continue
    groups[gid] = { tabs, active: isSavedPanelId(g.active) && tabs.includes(g.active) ? g.active : tabs[0] }
  }
  const leaves = collectLeafIds(tree0)
  // Each zone's split tree (naru task 3132); absent in a 3131-shape layout.
  const rawZoneTrees: Partial<Record<ZoneId, DockRoot>> = {}
  for (const z of ZONE_IDS) {
    const t = isObj(raw.zoneTrees) ? parseNode(raw.zoneTrees[z]) : null
    if (t !== null && t.kind === 'split') rawZoneTrees[z] = t
  }
  const allLeaves = [...leaves, ...ZONE_IDS.flatMap((z) => (rawZoneTrees[z] ? collectLeafIds(rawZoneTrees[z]) : []))]
  if (new Set(allLeaves).size !== allLeaves.length) return null
  // Prune leaves with no group (or another tree's group), then groups with no leaf.
  let tree = tree0 as DockRoot
  for (const id of leaves) if (groups[id] === undefined || zoneOfGroup(id) !== null) tree = removeLeaf(tree, id)
  const inTree = new Set(collectLeafIds(tree))
  for (const gid of Object.keys(groups)) if (!inTree.has(gid) && zoneOfGroup(gid) === null) delete groups[gid]
  const zoneTrees: Partial<Record<ZoneId, DockRoot>> = {}
  for (const z of ZONE_IDS) {
    let zt = rawZoneTrees[z] ?? split('row')
    for (const id of collectLeafIds(zt)) if (groups[id] === undefined || zoneOfGroup(id) !== z) zt = removeLeaf(zt, id)
    // A zone group its tree does not hold (a 3131-shape layout's one
    // `zone:<side>` stack) joins the tree, so no zoned panel is lost.
    const held = new Set(collectLeafIds(zt))
    for (const gid of Object.keys(groups)) {
      if (zoneOfGroup(gid) !== z || held.has(gid)) continue
      zt = replaceAtPath(zt, [], (n) => ({ ...n, children: [...n.children, { ratio: DEFAULT_RATIO, node: leaf(gid) }] }))
    }
    zoneTrees[z] = normalize(zt)
  }
  // The nav zone (mesa task 1574). A missing `nav` key is an empty zone. The
  // orb is no panel any more (naru task 1798): a saved `orb` is an unknown id
  // and dropped here, wherever it sat (a group tab, the nav list, a lastSpot).
  const nav: PanelId[] = []
  if (Array.isArray(raw.nav)) {
    for (const p of raw.nav) {
      if (!isSavedPanelId(p) || nav.includes(p)) continue
      if (seen.has(p)) return null
      nav.push(p)
    }
  }
  // Nothing docked is no layout (a preset takes over) — unless the nav zone
  // holds panels the layout itself named: docking the last group panel into
  // the nav leaves exactly that, and must survive a reload.
  if (Object.keys(groups).length === 0 && !(Array.isArray(raw.nav) && nav.length > 0)) return null
  const lastSpot: DockState['lastSpot'] = {}
  if (isObj(raw.lastSpot)) {
    for (const [p, s] of Object.entries(raw.lastSpot)) {
      if (!isSavedPanelId(p) || !isObj(s)) continue
      if (s.nav === true) {
        lastSpot[p] = { nav: true }
        continue
      }
      if (typeof s.zone === 'string' && (ZONE_IDS as readonly string[]).includes(s.zone)) {
        lastSpot[p] = { zone: s.zone as ZoneId }
        continue
      }
      if (!isPanelId(s.anchor)) continue
      const edge = s.edge
      if (edge === 'center' || edge === 'left' || edge === 'right' || edge === 'top' || edge === 'bottom') {
        lastSpot[p] = { anchor: s.anchor, edge }
      }
    }
  }
  // The zones' folds and sizes (naru task 3131); absent in older layouts.
  const zones: Partial<Record<ZoneId, ZoneState>> = {}
  if (isObj(raw.zones)) {
    for (const z of ZONE_IDS) {
      const v = raw.zones[z]
      if (!isObj(v)) continue
      const size = typeof v.size === 'number' && Number.isFinite(v.size) ? v.size : ZONE_DEFAULT_SIZE[z]
      zones[z] = { collapsed: v.collapsed === true, size: Math.round(Math.min(ZONE_MAX_SIZE, Math.max(ZONE_MIN_SIZE, size))) }
    }
  }
  const folded = Array.isArray(raw.folded) ? ZONE_IDS.filter((z) => (raw.folded as unknown[]).includes(z)) : []
  return { tree: normalize(tree), groups, nav, lastSpot, zones, zoneTrees, folded }
}

export function defaultStore(): DockStore {
  return {
    v: 3,
    active: DEFAULT_LAYOUT_ID,
    layouts: Object.entries(PRESETS).map(([id, p]) => ({ id, name: p.name, builtin: true, state: p.make() })),
  }
}

/**
 * Total: garbage is the default store; a layout that does not parse is
 * replaced by its preset (a built-in) or dropped (a user one). A built-in is
 * tracked by its id (`talk`/`review`/`build`), never its name, so it may be
 * renamed. A v1 store (before built-ins could be deleted) has the missing
 * built-ins put back; a v2 one keeps a deleted one deleted, and an empty one
 * is the default store (a store always holds a layout).
 */
export function parseStore(raw: unknown): DockStore {
  if (!isObj(raw) || (raw.v !== 1 && raw.v !== 2 && raw.v !== 3) || !Array.isArray(raw.layouts)) return defaultStore()
  const layouts: SavedLayout[] = []
  const ids = new Set<string>()
  for (const l of raw.layouts) {
    if (!isObj(l) || typeof l.id !== 'string' || typeof l.name !== 'string' || ids.has(l.id)) continue
    const builtin = l.id in PRESETS
    const state = parseState(l.state) ?? (builtin ? PRESETS[l.id].make() : null)
    if (state === null) continue
    const name = l.name.trim()
    ids.add(l.id)
    layouts.push({ id: l.id, name: raw.v === 1 && builtin ? PRESETS[l.id].name : name === '' ? l.id : name, builtin, state })
  }
  if (raw.v === 1) {
    for (const [id, p] of Object.entries(PRESETS)) {
      if (!ids.has(id) && id !== 'dock') layouts.splice(Object.keys(PRESETS).indexOf(id), 0, { id, name: p.name, builtin: true, state: p.make() })
    }
  }
  if (layouts.length === 0) return defaultStore()
  const active = typeof raw.active === 'string' && layouts.some((l) => l.id === raw.active) ? raw.active : layouts[0].id
  // A store from before the edge zones (v1, v2) gains the Dock layout once,
  // last in the switcher and not active; from v3 a deleted Dock stays deleted.
  if (raw.v !== 3 && !ids.has('dock')) {
    let name = PRESETS.dock.name
    for (let n = 2; layouts.some((l) => l.name === name); n++) name = `${PRESETS.dock.name} ${n}`
    layouts.push({ id: 'dock', name, builtin: true, state: PRESETS.dock.make() })
  }
  return { v: 3, active, layouts }
}

export function serializeStore(store: DockStore): string {
  return JSON.stringify(store)
}

export function loadStore(): DockStore {
  try {
    return parseStore(JSON.parse(localStorage.getItem(DOCK_STORAGE_KEY) ?? ''))
  } catch {
    return defaultStore()
  }
}

export function saveStore(store: DockStore): void {
  try {
    localStorage.setItem(DOCK_STORAGE_KEY, serializeStore(store))
  } catch {
    // Machine-local convenience: a full or blocked store costs the memory only.
  }
}

/**
 * Trailing-edge debounce for the store write: a divider drag changes the store
 * on every mousemove, and `localStorage` is synchronous. `flush` writes what is
 * pending at once (unmount, page hide), so the final state is never lost.
 */
export function debouncedSaver(save: (s: DockStore) => void, ms: number) {
  let pending: DockStore | null = null
  let timer: ReturnType<typeof setTimeout> | null = null
  const flush = () => {
    if (timer !== null) clearTimeout(timer)
    timer = null
    if (pending !== null) {
      const s = pending
      pending = null
      save(s)
    }
  }
  return {
    schedule(s: DockStore) {
      pending = s
      if (timer !== null) clearTimeout(timer)
      timer = setTimeout(flush, ms)
    },
    flush,
  }
}

export function activeLayout(store: DockStore): SavedLayout {
  return store.layouts.find((l) => l.id === store.active) ?? store.layouts[0]
}

/** An edit lands in the active layout, live. */
export function updateActive(store: DockStore, state: DockState): DockStore {
  return { ...store, layouts: store.layouts.map((l) => (l.id === store.active ? { ...l, state } : l)) }
}

export function selectLayout(store: DockStore, id: string): DockStore {
  return store.layouts.some((l) => l.id === id) ? { ...store, active: id } : store
}

/** "+": the current arrangement under a new name (made unique), now active. */
export function saveAs(store: DockStore, name: string): DockStore {
  const base = name.trim()
  if (base === '') return store
  let unique = base
  for (let n = 2; store.layouts.some((l) => l.name === unique); n++) unique = `${base} ${n}`
  let id = `u-${newSplitId()}`
  while (store.layouts.some((l) => l.id === id)) id = `u-${newSplitId()}`
  const state = activeLayout(store).state
  return { ...store, active: id, layouts: [...store.layouts, { id, name: unique, builtin: false, state }] }
}

/** A built-in goes back to its preset. */
export function resetLayout(store: DockStore, id: string): DockStore {
  const p = PRESETS[id]
  if (!p) return store
  return { ...store, layouts: store.layouts.map((l) => (l.id === id ? { ...l, state: p.make() } : l)) }
}

/** Any layout, built-in or not — but never the last one. Deleting the active
 *  one falls back to the first. */
export function deleteLayout(store: DockStore, id: string): DockStore {
  if (store.layouts.length <= 1 || !store.layouts.some((l) => l.id === id)) return store
  const layouts = store.layouts.filter((l) => l.id !== id)
  return { ...store, layouts, active: store.active === id ? layouts[0].id : store.active }
}

/** Trimmed; an empty name or one another layout already wears is refused. */
export function renameLayout(store: DockStore, id: string, name: string): DockStore {
  const next = name.trim()
  if (next === '' || !store.layouts.some((l) => l.id === id)) return store
  if (store.layouts.some((l) => l.id !== id && l.name === next)) return store
  return { ...store, layouts: store.layouts.map((l) => (l.id === id ? { ...l, name: next } : l)) }
}

/** One step left (-1) or right (+1); the ends do not wrap. */
export function moveLayout(store: DockStore, id: string, delta: -1 | 1): DockStore {
  const from = store.layouts.findIndex((l) => l.id === id)
  const to = from + delta
  if (from < 0 || to < 0 || to >= store.layouts.length) return store
  const layouts = [...store.layouts]
  ;[layouts[from], layouts[to]] = [layouts[to], layouts[from]]
  return { ...store, layouts }
}

/** The built-ins (by id) the store no longer holds. */
export function missingBuiltins(store: DockStore): string[] {
  return Object.keys(PRESETS).filter((id) => !store.layouts.some((l) => l.id === id))
}

/** Appends each missing built-in in its default arrangement (a name another
 *  layout wears gets a number); every layout still there, renamed or edited,
 *  is untouched. */
export function restoreDefaultLayouts(store: DockStore): DockStore {
  const missing = missingBuiltins(store)
  if (missing.length === 0) return store
  const layouts = [...store.layouts]
  for (const id of missing) {
    let name = PRESETS[id].name
    for (let n = 2; layouts.some((l) => l.name === name); n++) name = `${PRESETS[id].name} ${n}`
    layouts.push({ id, name, builtin: true, state: PRESETS[id].make() })
  }
  return { ...store, layouts }
}
