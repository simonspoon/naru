import { useCallback, useEffect, useMemo, useRef, useState } from 'react'
import { createPortal } from 'react-dom'
import './App.css'
import { getCcUsage, getGitStatus, getNaruVersion, getTask, listInbox, listProjects, listTasks } from './api'
import { AgentSidebar } from './components/AgentSidebar'
import { CustomPanel } from './components/CustomPanel'
import { PluginDockSync } from './components/PluginDockSync'
import { PluginPage, PluginShell } from './components/PluginShell'
import { AudioAdminPanel } from './components/AudioAdminPanel'
import { ProjectsPanel } from './components/ProjectsPanel'
import { CommandPalette } from './components/CommandPalette'
import { CreateProjectModal } from './components/CreateProjectModal'
import { ProjectSwitcher } from './components/ProjectSwitcher'
import { WorkflowsPanel } from './components/WorkflowsPanel'
import { DockBar, DockLayout } from './components/DockLayout'
import { DockSlot } from './components/DockSlot'
import { useDockStore, type Update } from './useDockStore'
import {
  agentPanels,
  applyProjectNames,
  customPanelId,
  customPanels,
  isInstancePanelId,
  isVisible,
  openAgentPanel,
  openCustomPanel,
  openProjectPanel,
  openWorkflowPanel,
  groupOf,
  panelInstances,
  panelVerb,
  pluginPanelId,
  pluginPanels,
  projectPanelId,
  projectPanels,
  workflowPanelId,
  workflowPanels,
  foldAll,
  guardLocked,
  toggleZone,
  zoneOpen,
  zoneState,
  ZONE_ACTION,
  ZONE_IDS,
  type AgentPanelId,
  type PanelId,
} from './dockLayout'
import { hostFor } from './lib/dockHosts'
import { DoneToasts } from './components/DoneToasts'
import { PhoneTabBar } from './components/PhoneTabBar'
import { PtyPool } from './components/PtyPool'
import { AmbientBadge } from './components/AmbientBadge'
import { HeaderGit } from './components/HeaderGit'
import { PanelsDrawer } from './components/PanelsDrawer'
import { inboxFilterFromPath, type InboxFilter } from './inboxFilter'
import { unreadCount } from './inboxRead'
import { chordLabel, matchesShortcut, shortestChord, type Keymap } from './keymap'
import { useKeymap } from './keymapStore'
import { rememberView } from './lastView'
import { AgentWatcherView } from './pages/AgentWatcherView'
import { SystemView } from './pages/SystemView'
import { InboxView } from './pages/InboxView'
import { LibraryView } from './pages/LibraryView'
import { KbView } from './pages/KbView'
import { AmbientView } from './pages/AmbientView'
import { MicPanel } from './components/MicPanel'
import { PanelsPanel } from './components/PanelsPanel'
import { TemplatesView } from './pages/TemplatesView'
import { isKbPath, kbPathFromRoute } from './kbFilter'
import { splitHashQuery } from './ccOrigin'
import { CC_PLUGIN_ID, ccRedirectHash, landingHash } from './ccRedirect'
import { LiveSessionBoardsPage } from './pages/LiveSessionBoardsPage'
import { usePlugins } from './pluginStore'
import { dockPanelEntries, navRows } from './plugins'
import { parsePluginRoute } from './pluginRoute'
import { LiveHub, type LiveDock } from './components/LiveHub'
import { ProjectTasksPage } from './pages/ProjectTasksPage'
import { projectPageRoute } from './projectTabs'
import { legacyScriptsRedirect, libraryPanelRoute, libraryRouteFromPath, type LibraryRoute } from './libraryTab'
import { WorkflowsOverview } from './pages/WorkflowsOverview'
import { WorkflowBuilderView } from './pages/WorkflowBuilderView'
import type { Workflow } from './types/Workflow'
import { SettingsView } from './pages/SettingsView'
import { isSettingsPath, settingsTabFromPath, type SettingsTab } from './settingsTab'
import { detectNativeHost } from './nativeHost'
import { TerminalPage } from './pages/TerminalPage'
import { closeTerminalInstance } from './lib/terminalShells'
import { loadMainCollapsed, saveMainCollapsed } from './mainCollapse'
import { buildStatuses } from './projectStatus'
import { recordRecent } from './recentProjects'
import { isPhone, onPhoneTierChange, usePhoneTier } from './phoneTier'
import { useSpatialNav } from './spatialNav'
import { useFetch } from './useFetch'
import { publishStale, staleBuild, subscribeBuildCheck } from './buildCheck'
import { usagePct, usageSeverity } from './usageMeter'
import { useVisualViewportHeightVar } from './visualViewport'

// Hash-based routing: #/ (placeholder), #/projects/:id,
// #/projects/:id/tasks/:tid (task open in the side panel),
// #/projects/:id/workflows, #/projects/:id/workflows/:sid,
// #/projects/:id/git (working-tree status + per-file diffs),
// #/projects/:id/files (file tree + content viewer),
// #/projects/:id/terminal (the Terminal page's shell panes, rooted at the
// project's local_path — the project-scoped twin of #/terminal below),
// #/projects/:id/dashboard (project-scoped CC telemetry),
// #/projects/:id/settings (this project's folder / parent / archive — not to
// be confused with #/settings, the global ~/.mesa/config.json editor),
// #/projects/:id/create-task (opens straight into the create-task form;
// closing/saving it returns to the plain project URL — see
// ProjectTasksPage's `createTask` prop), #/terminal (global shell pane-tree;
// TerminalPage is a permanent sibling mount, not resolved into `page` — see
// the render below), #/library/scripts (the Library's Scripts tab: the global
// store of user-authored shell scripts and their generated run forms — a script
// may bind a project but does not have to; #/scripts redirects there),
// #/library/scripts/runs/:id (one stored
// run, live or long finished — a run outlives the tab that started it since
// mesa task 1224, so it needs an address a reload can land on). The spoken
// conversation is no
// route at all (mesa task 857): it lives in the header (`LiveHub`), which is
// mounted for the life of the app, because a live turn may `navigate` this
// browser somewhere else and the conversation has to survive the navigation
// it just performed. `#/live` survives only as a verb — LiveHub intercepts it,
// opens the conversation panel — a right-hand sidebar since task 887,
// portalled into the `.live-slot` below — and puts the hash back.
//
// Every project-tab route is *recorded* browser-local as the last
// view (`lastView.ts`), so the nav's project links reopen it.
// Links only, apart from the retired `#/scripts` addresses (`HashRedirect`,
// mesa task 1676), so these routes stay refresh- and back-stable.
function useHashPath(): string {
  // `rememberView` runs *before* the state update, not in an effect: the nav's
  // links read the remembered tab during render, and an effect would land a
  // render too late, leaving them one navigation stale.
  const read = () => {
    const p = window.location.hash.slice(1) || '/'
    rememberView(p)
    return p
  }
  const [path, setPath] = useState(read)
  useEffect(() => {
    const onChange = () => setPath(read())
    window.addEventListener('hashchange', onChange)
    return () => window.removeEventListener('hashchange', onChange)
  }, [])
  return path
}

// Legacy #/tasks/:id links: resolve the task's project, then rewrite the
// hash into the panel route.
function LegacyTaskRedirect({ taskId }: { taskId: number }) {
  const { data: task, error } = useFetch(
    () => getTask(taskId),
    `legacy-task-${taskId}`,
  )
  useEffect(() => {
    if (task) {
      window.location.hash = `#/projects/${task.project_id}/tasks/${task.id}`
    }
  }, [task])
  if (error) return <p className="error">{error}</p>
  return <p className="muted">Loading…</p>
}

// A retired address: rewrite the hash to where its content now lives (replace,
// so Back does not bounce through the old one).
function HashRedirect({ to }: { to: string }) {
  useEffect(() => {
    window.location.replace(to)
  }, [to])
  return <p className="muted">Loading…</p>
}

// `#/` (naru task 3025): the CC Dashboard plugin's page when it is up, the
// projects panel when it is not. Decided once per page load, from the first
// plugin list that arrives, so a later status change never moves the landing.
let landing: string | null = null

// On the dock tiers `#/projects` is a panel verb that reveals the panel and
// puts the hash back (`PANEL_VERBS`), so redirecting to it from `#/` would
// loop: there the panel is revealed in place and `#/` stays.
function Landing({ revealProjects }: { revealProjects: (() => void) | null }) {
  const { list } = usePlugins()
  landing ??= landingHash(list)
  const inPlace = landing === '#/projects' && revealProjects !== null
  useEffect(() => {
    if (inPlace) revealProjects()
  }, [inPlace, revealProjects])
  if (landing === null) return <p className="muted">Loading…</p>
  if (inPlace) return <p className="muted placeholder">Select a project.</p>
  return <HashRedirect to={landing} />
}

// The header's right-hand plan-limit chips (mesa task 834): how much of the
// Claude subscription's 5-hour and 7-day windows is spent, on every page. The
// same `/api/cc/usage` read the CC dashboard's Subscription Limits card makes
// — one live network call per server cache miss, so poll on its 60s TTL — and
// the same clamp/severity arithmetic (`usageMeter.ts`), never a second copy.
//
// Decoration, like the version beside the wordmark: it renders nothing while
// loading, on an error (no token, offline — a permanent state on a machine
// that never authenticated), or for a window the plan does not meter. The
// dashboard card is where an unavailable read is explained.
function HeaderUsage() {
  const { data } = useFetch(getCcUsage, 'cc-usage-header', { pollMs: 60000 })
  const windows: { label: string; title: string; pct: number }[] = []
  for (const [label, title, w] of [
    ['5h', '5-hour session window', data?.five_hour],
    ['7d', '7-day window (all models)', data?.seven_day],
  ] as const) {
    const pct = usagePct(w)
    if (pct !== null) windows.push({ label, title, pct })
  }
  if (windows.length === 0) return null
  return (
    <div className="header-usage" aria-label="Claude plan limits">
      {windows.map(({ label, title, pct }) => (
        <span
          key={label}
          className={`header-usage-chip ${usageSeverity(pct)}`}
          title={`${title} · ${pct.toFixed(0)}% of plan limit`}
        >
          <span className="header-usage-label">{label}</span>
          <span className="header-usage-pct">{pct.toFixed(0)}%</span>
        </span>
      ))}
    </div>
  )
}

// Cmd+K or Cmd+Shift+P (Mac) / Ctrl+K or Ctrl+Shift+P (elsewhere) opens the
// command palette, wherever the app is mounted — the `command-palette` action in `keymap.ts`,
// which is what makes it rebindable from Settings (mesa task 1079) and folds
// the two platforms' modifiers into one `Mod`. Always preventDefault so the
// browser's own binding for whatever chord this is never fires underneath it.
// The dock's edge-zone shortcuts (naru task 3131, docs/dock.md "Edge zones"):
// one per zone folds or unfolds it, one folds every open zone and back. Docked
// tiers only. A surface that already used the key keeps it (CodeMirror's
// Ctrl-B on a Mac; xterm stops the keys it sends to the shell), and a fold
// that would hide a board holding unsent ink does nothing.
function useDockZoneShortcuts(enabled: boolean, update: Update, locked: ReadonlySet<PanelId>, keymap: Keymap) {
  useEffect(() => {
    if (!enabled) return
    const onKey = (e: KeyboardEvent) => {
      if (e.defaultPrevented) return
      const zone = ZONE_IDS.find((z) => matchesShortcut(ZONE_ACTION[z], e, keymap))
      const all = zone === undefined && matchesShortcut('dock-fold-all', e, keymap)
      if (zone === undefined && !all) return
      e.preventDefault()
      update(guardLocked(locked, (s) => (zone !== undefined ? toggleZone(s, zone) : foldAll(s))))
    }
    window.addEventListener('keydown', onKey)
    return () => window.removeEventListener('keydown', onKey)
  }, [enabled, update, locked, keymap])
}

function useCommandPaletteShortcut(onOpen: () => void, keymap: Keymap) {
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (!matchesShortcut('command-palette', e, keymap)) return
      // A surface that already used the key keeps it: CodeMirror's Ctrl-K
      // (delete to line end) on a Mac, for one.
      if (e.defaultPrevented) return
      e.preventDefault()
      onOpen()
    }
    window.addEventListener('keydown', onKey)
    return () => window.removeEventListener('keydown', onKey)
  }, [onOpen, keymap])
}

// The latest `hash` that is a Main page (naru task 3073): the Main panel's
// address while a project tab holds the real one. A project view, a panel verb
// or `#/live` is never recorded — on the dock tiers none of them is Main's
// page. Null when the page loaded on one and has been on no Main page since.
function useMainHash(hash: string): string | null {
  const { path } = splitHashQuery(hash)
  const record = projectPageRoute(path) === null && panelVerb(path) === null && path !== '/live'
  const [main, setMain] = useState<string | null>(record ? hash : null)
  if (record && main !== hash) setMain(hash)
  return record ? hash : main
}

function isPanelVerb(hash: string): boolean {
  return panelVerb(hash) !== null
}

function App() {
  const hash = useHashPath()
  // A query (`?project=<id>`) is split off before any route pattern runs: a
  // `[^/]+` id segment would otherwise swallow it.
  const { path } = splitHashQuery(hash)
  // Bumped after project create/rename/delete so the sidebar refetches.
  const [navVersion, setNavVersion] = useState(0)
  const [paletteOpen, setPaletteOpen] = useState(false)
  // The element LiveHub portals its conversation panel into (mesa task 887).
  // State written by a ref callback, not read out of the DOM: the slot is
  // rendered in this same commit, so it does not exist while the hub above is
  // rendering, and the ref landing is what says it does now.
  const [liveSlot, setLiveSlot] = useState<HTMLDivElement | null>(null)
  // The dock (mesa task 1567, docs/dock.md): on the desktop tiers every panel
  // but the nav is a dockable panel; the phone tier keeps its drawers and tab
  // bar exactly as they were.
  const docked = !usePhoneTier()
  const dock = useDockStore()
  const [boardFrozen, setBoardFrozen] = useState(false)
  const locked = useMemo<ReadonlySet<PanelId>>(
    () => new Set<PanelId>(boardFrozen ? ['board'] : []),
    [boardFrozen],
  )
  const { hide, update: dockUpdate } = dock
  // A card in the docked Agents panel opens its agent as a tab beside it
  // (naru task 2313).
  const openAgentTab = useCallback(
    (p: AgentPanelId, label: string) => dockUpdate((s) => openAgentPanel(s, p, label)),
    [dockUpdate],
  )
  // The Library's "open as panel" opens a custom panel tab (naru task 2613).
  const openCustomTab = useCallback(
    (itemKey: string, label: string) => dockUpdate((s) => openCustomPanel(s, customPanelId(itemKey), label)),
    [dockUpdate],
  )

  // What the keyboard is bound to right now — the shipped chords until the
  // one `GET /api/config/keymap` this page makes resolves (mesa task 1079).
  const keymap = useKeymap()
  useCommandPaletteShortcut(() => setPaletteOpen(true), keymap)
  useDockZoneShortcuts(docked, dockUpdate, locked, keymap)
  // h/j/k/l + arrow-key spatial focus nav (mesa spec 449 story 454): a
  // second global window keydown listener, disjoint key set from the
  // shortcut above, mounted alongside it per arch-449-keyboard.md §3.
  useSpatialNav(keymap)
  // Keeps `--visual-viewport-height` current for the phone tier's
  // keyboard-aware shell (mesa task 560). Mounted here because `#root` is the
  // element the var sizes and App is the only permanent owner of it.
  useVisualViewportHeightVar()
  // The two phone drawers' open state lives here rather than inside each of
  // them (mesa task 556): the phone tab bar's Agents/More slots open them, so
  // a third party drives what used to be two private booleans. The agents
  // sidebar is a permanent mount that only ever toggles CSS, never unmounts,
  // which is what keeps its live PTY sessions alive across a tab switch. The
  // left drawer (the Panels list, naru task 3173) mounts only while open; the
  // desktop tiers have no left sidebar, the dock's left zone is the nav.
  const [panelsDrawerOpen, setPanelsDrawerOpen] = useState(false)
  const agentsVisible = isVisible(dock.state, 'agents')
  const terminalVisible = isVisible(dock.state, 'terminal')
  const watcherVisible = isVisible(dock.state, 'watcher')
  const systemVisible = isVisible(dock.state, 'system')
  const audioVisible = isVisible(dock.state, 'audio')
  const projectsVisible = isVisible(dock.state, 'projects')
  const inboxVisible = isVisible(dock.state, 'inbox')
  const ambientVisible = isVisible(dock.state, 'ambient')
  const micVisible = isVisible(dock.state, 'mic')
  const markVisible = isVisible(dock.state, 'mark')
  const panelsVisible = isVisible(dock.state, 'panels')
  const kbVisible = isVisible(dock.state, 'kb')
  const workflowsAllVisible = isVisible(dock.state, 'workflows-all')
  const workflowsVisible = isVisible(dock.state, 'workflows')
  const libraryVisible = isVisible(dock.state, 'library')
  const settingsVisible = isVisible(dock.state, 'settings')
  // The Inbox panel's sub-view (naru task 3035): set by the `#/inbox[/…]`
  // verb, switched in place by the panel's own tabs. Adjusted during render
  // off the changed path, ahead of the effect below that bounces the hash.
  const [inboxPanelFilter, setInboxPanelFilter] = useState<InboxFilter>('new')
  const [inboxSeenPath, setInboxSeenPath] = useState<string | null>(null)
  const [kbPanelNote, setKbPanelNote] = useState<string | null>(null)
  const [libraryPanelRouteState, setLibraryPanelRoute] = useState<LibraryRoute>({ tab: 'claude-code', runId: null })
  const [settingsPanelTab, setSettingsPanelTab] = useState<SettingsTab>('hooks')
  if (path !== inboxSeenPath) {
    setInboxSeenPath(path)
    const sub = inboxFilterFromPath(path)
    if (sub !== null) setInboxPanelFilter(sub)
    // Likewise the Knowledge base panel's note (naru task 3037): `#/kb` is
    // its front page, `#/kb/<path>` that note; links inside switch in place.
    if (isKbPath(path)) setKbPanelNote(kbPathFromRoute(path))
    // And the Library panel's tab and run (naru task 3039), old Scripts
    // addresses included; its tabs, runs and links switch in place.
    const lib = libraryPanelRoute(path)
    if (lib !== null) setLibraryPanelRoute(lib)
    // And the Settings panel's tab (naru task 3040); its strip switches in place.
    if (isSettingsPath(path)) setSettingsPanelTab(settingsTabFromPath(path, detectNativeHost(window as unknown as Record<string, unknown>) !== null))
  }
  // Docked, a project route opens that project as its own tab (naru task
  // 3073, docs/dock.md "Project tabs") and the Main panel keeps the page it
  // had: `mainHash` is the latest Main page address (`useMainHash`; null
  // while the page has loaded on one and been nowhere else), and the page
  // matches below read it. Each project tab shows the last address it was on
  // (`projectTabHashes`), so its links and views move it, not Main.
  const projectRoute = docked ? projectPageRoute(path) : null
  // The project the address is on: on the dock tiers, the project tab it
  // opened.
  const activeProjectId = projectPageRoute(path)?.projectId ?? null
  const mainHash = useMainHash(hash)
  const pageHash = projectRoute === null ? hash : mainHash
  const pagePath = splitHashQuery(pageHash ?? '').path
  const [projectTabHashes, setProjectTabHashes] = useState<Record<number, string>>({})
  if (projectRoute !== null && projectTabHashes[projectRoute.projectId] !== hash) {
    setProjectTabHashes({ ...projectTabHashes, [projectRoute.projectId]: hash })
  }
  const chatVisible = isVisible(dock.state, 'chat')
  const boardVisible = isVisible(dock.state, 'board')
  // Further Terminal panels (naru task 3071), each its own shell. One that
  // leaves the dock — its × or a layout switch — takes its shell with it.
  const terminalInstancesKey = panelInstances(dock.state, 'terminal').filter(isInstancePanelId).sort().join(' ')
  const terminalInstances = useMemo(() => (terminalInstancesKey === '' ? [] : terminalInstancesKey.split(' ')), [terminalInstancesKey])
  const openTerminalInstances = useRef<string[]>([])
  useEffect(() => {
    for (const id of openTerminalInstances.current) if (!terminalInstances.includes(id)) closeTerminalInstance(id)
    openTerminalInstances.current = terminalInstances
  }, [terminalInstances])
  const agentTabs = useMemo(
    () => agentPanels(dock.state).map((id) => ({ id, visible: isVisible(dock.state, id) })),
    [dock.state],
  )
  // The latest dock state, so the callbacks below stay stable for LiveHub's
  // effects.
  const dockStateRef = useRef(dock.state)
  useEffect(() => {
    dockStateRef.current = dock.state
  }, [dock.state])
  const reveal = dock.reveal
  const revealProjects = useCallback(() => reveal('projects'), [reveal])
  // Opens a project's tab, or brings it forward; its label follows the
  // project list (`applyProjectNames` below).
  const openProjectTab = useCallback(
    (id: number) => {
      const p = projectPanelId(id)
      dockUpdate((s) => openProjectPanel(s, p, s.labels?.[p] ?? `Project ${id}`))
    },
    [dockUpdate],
  )
  // A workflow opened from a Workflows panel gets its own tab beside that
  // panel (naru task 3091, docs/dock.md "Workflow tabs"), never Main or its
  // project's tab. `workflowTabs` keeps each one's project (for its builder)
  // and the panel it was opened from (where its "← workflows" goes back to).
  const [workflowTabs, setWorkflowTabs] = useState<Record<number, { projectId: number | null; from: PanelId }>>({})
  const openWorkflowTab = useCallback(
    (w: Workflow, from: PanelId) => {
      const p = workflowPanelId(w.id)
      setWorkflowTabs((t) => ({ ...t, [w.id]: { projectId: w.project_id, from } }))
      dockUpdate((s) => openWorkflowPanel(s, p, w.name, from))
    },
    [dockUpdate],
  )
  const openDashboard = useCallback(() => reveal(pluginPanelId(CC_PLUGIN_ID)), [reveal])
  const openMark = useCallback(() => reveal('mark'), [reveal])
  // The Panels panel (naru task 3172): its rows, the dock group that last took
  // focus (view-state, never saved in the layout) and a counter that sends
  // focus to its filter box.
  const { list: pluginList } = usePlugins()
  const pluginPanelInfos = useMemo(() => (pluginList === null ? [] : dockPanelEntries(pluginList)), [pluginList])
  // Plugin pages with no dock panel: a row in the list that follows their address.
  const pluginPageRows = useMemo(
    () => (pluginList === null ? [] : navRows(pluginList).filter((r) => !r.panel)),
    [pluginList],
  )
  // The phone drawer navigates to a plugin's page, so a panel-only plugin has
  // no row there (naru task 3173).
  const phonePluginPanels = useMemo(() => {
    const paged = new Set((pluginList === null ? [] : navRows(pluginList)).map((r) => `plugin:${r.id}`))
    return pluginPanelInfos.filter((p) => paged.has(p.id))
  }, [pluginList, pluginPanelInfos])
  const [focusedGroup, setFocusedGroup] = useState<string | null>(null)
  const [panelsFocusSeq, setPanelsFocusSeq] = useState(0)
  const openPanels = useCallback(() => {
    reveal('panels')
    setPanelsFocusSeq((n) => n + 1)
  }, [reveal])
  const revealedRef = useRef<PanelId | null>(null)
  const focusedPanel = focusedGroup === null ? null : (dock.state.groups[focusedGroup]?.active ?? null)
  const noteFocus = useCallback((e: Event) => {
    // A click into a framed panel (a plugin page) reaches the parent only as
    // the window's blur, with the frame now the active element.
    const t = e.type === 'blur' ? document.activeElement : e.target
    const el = t instanceof Element ? t : null
    if (el === null || el.closest('.dock-host-panels')) return
    const g = el.closest('[data-group]')?.getAttribute('data-group') ?? null
    if (g !== null && dockStateRef.current.groups[g]?.active !== 'panels') setFocusedGroup(g)
  }, [])
  // A row click makes the revealed panel the focused one once the layout holds it.
  const revealFromPanels = useCallback(
    (id: PanelId) => {
      // Already the front tab: the reveal changes no state, so mark it now.
      const g = groupOf(dockStateRef.current, id)
      if (g !== null && dockStateRef.current.groups[g].active === id) setFocusedGroup(g)
      else revealedRef.current = id
      reveal(id)
    },
    [reveal],
  )
  // Native listeners, not React props: panel bodies are portalled from App,
  // so their synthetic events never bubble through `.dock-area`.
  // A callback ref (React 19 cleanup), so the listeners follow the element
  // itself, which mounts later than App's first effects.
  const dockAreaRef = useCallback(
    (el: HTMLDivElement | null) => {
      if (el === null) return
      el.addEventListener('focusin', noteFocus, true)
      el.addEventListener('pointerdown', noteFocus, true)
      window.addEventListener('blur', noteFocus)
      return () => {
        el.removeEventListener('focusin', noteFocus, true)
        el.removeEventListener('pointerdown', noteFocus, true)
        window.removeEventListener('blur', noteFocus)
      }
    },
    [noteFocus],
  )
  useEffect(() => {
    const id = revealedRef.current
    if (id === null) return
    revealedRef.current = null
    const g = groupOf(dock.state, id)
    if (g !== null) setFocusedGroup(g)
  }, [dock.state])
  useEffect(() => {
    if (!docked) return
    const onKey = (e: KeyboardEvent) => {
      if (e.defaultPrevented || !matchesShortcut('dock-panels', e, keymap)) return
      e.preventDefault()
      openPanels()
    }
    window.addEventListener('keydown', onKey)
    return () => window.removeEventListener('keydown', onKey)
  }, [docked, keymap, openPanels])
  const liveDock = useMemo<LiveDock | null>(
    () =>
      docked ? { chatVisible, boardVisible, markVisible, reveal, hide, setBoardFrozen } : null,
    [docked, chatVisible, boardVisible, markVisible, reveal, hide],
  )
  const [agentsCollapsed, setAgentsCollapsed] = useState(true)
  // The main panel folded to a rail so the live and agents panels take its
  // width (mesa task 1485). Desktop tiers only: App.css ignores the class on
  // the phone tier, where main is the whole screen.
  const [mainCollapsed, setMainCollapsedState] = useState(loadMainCollapsed)
  // Whether the agents panel's auto-fold below is what folded main right now.
  // Any deliberate change (the toggle, the rail, a nav click, a route change)
  // clears it, so closing the panel never undoes a fold the person made.
  const autoFolded = useRef(false)
  const setMainCollapsed = (collapsed: boolean) => {
    autoFolded.current = false
    saveMainCollapsed(collapsed)
    setMainCollapsedState(collapsed)
  }
  // Opening the agents panel folds main, so it opens as full-width cards
  // (mesa task 1491); a phone has no fold to make. Edge-triggered, and never
  // persisted (a reload must not start on it): closing the panel gives the fold
  // back, but only if this effect made it and nothing has changed it since.
  const agentsWereCollapsed = useRef(true)
  useEffect(() => {
    if (agentsWereCollapsed.current && !agentsCollapsed && !isPhone() && !mainCollapsed) {
      autoFolded.current = true
      setMainCollapsedState(true)
    } else if (!agentsWereCollapsed.current && agentsCollapsed && autoFolded.current) {
      autoFolded.current = false
      setMainCollapsedState(false)
    }
    agentsWereCollapsed.current = agentsCollapsed
    // Edge-triggered on the panel alone; `mainCollapsed` is read at the edge.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [agentsCollapsed])
  // Choosing somewhere to go — a nav click (handled on `.shell-body`) or a
  // route change from anywhere, the live agent's `navigate` included — brings
  // a folded main back. The first run is the mount, which must keep the
  // remembered fold.
  const seenPath = useRef(path)
  useEffect(() => {
    if (seenPath.current === path) return
    seenPath.current = path
    autoFolded.current = false
    saveMainCollapsed(false)
    setMainCollapsedState(false)
  }, [path])
  // Docked, a route change brings the main panel forward (it may be a background
  // tab or closed), and `#/terminal` is a verb like `#/live`: it shows the
  // terminal panel and the hash goes back to where the person was, since the
  // terminal is a panel here, not a page. `bounced` stops the put-back, which
  // is itself a path change, from pulling main back over the terminal.
  const prevHash = useRef(isPanelVerb(hash) ? '#/' : `#${hash}`)
  const bounced = useRef(false)
  // `null` until the first run: the mount keeps the remembered layout (a
  // closed main stays closed over a reload), except that a page loaded *on*
  // `#/terminal` still has to bounce.
  const dockSeenPath = useRef<string | null>(null)
  useEffect(() => {
    if (!docked || dockSeenPath.current === path) return
    const first = dockSeenPath.current === null
    dockSeenPath.current = path
    const verb = panelVerb(path)
    // A project route opens its tab even on the first run: project tabs are
    // not saved, so a reload on one has to open it again.
    const project = projectPageRoute(path)
    if (first && !verb && !project) return
    if (verb) {
      bounced.current = true
      reveal(verb)
      window.location.replace(isPanelVerb(prevHash.current.slice(1)) ? '#/' : prevHash.current)
      return
    }
    prevHash.current = `#${hash}`
    if (bounced.current) {
      bounced.current = false
      return
    }
    if (project) openProjectTab(project.projectId)
    else reveal('main')
  }, [path, hash, docked, reveal, openProjectTab])
  // Crossing the 600px boundary closes both phone drawers: they are fixed
  // overlays on the phone tier, and a drawer left open while the window grew
  // would be stranded open (or open on return) without anyone having asked.
  // Keyed on the *crossing*, not on the current value, so within a tier
  // manual toggles survive (mesa task 562).
  useEffect(
    () =>
      onPhoneTierChange((phone) => {
        setPanelsDrawerOpen(false)
        if (phone) setAgentsCollapsed(true)
      }),
    [],
  )
  // One inbox poll for two badges. The sidebar's nav entry and the phone tab
  // bar both show the count of items still UNREAD (mesa task 831 — before it,
  // the count was every item, which never went down while triage was pending),
  // and a fetch each would let them skew by up to a poll interval —
  // `useFetch` caches nothing
  // across components, so an identical `key` in both would still be two
  // independent requests.
  const { data: inbox } = useFetch(() => listInbox(), 'inbox-nav', {
    pollMs: 5000,
  })
  const unread = unreadCount(inbox)
  // The projects and their status chips for the palette and the header's
  // project switcher (naru task 2805), fetched here once for both — the
  // sidebar keeps its own polls, at the same intervals. Archived projects are
  // included: the palette keeps them reachable.
  const { data: allProjects } = useFetch(
    () => listProjects(true),
    `projects-app-${navVersion}`,
    { pollMs: 5000 },
  )
  // Project tabs (naru task 3073) are titled by their project's current name.
  useEffect(() => {
    if (allProjects) dockUpdate((s) => applyProjectNames(s, allProjects))
  }, [allProjects, dock.state, dockUpdate])
  // The address follows the project tab brought forward — a click on it, or
  // the tab left in front by a close — so the nav, the Workflows panel and the
  // links inside the tab read the project on screen. Main brought forward puts
  // main's address back, and so does closing the tab the address is on.
  const projectTabsSeen = useRef<{ open: Set<PanelId>; front: Set<PanelId> } | null>(null)
  useEffect(() => {
    const open = new Set<PanelId>(projectPanels(dock.state))
    // On screen only: a folded zone's front tab (naru task 3131) is not.
    const front = new Set<PanelId>(Object.values(dock.state.groups).map((g) => g.active).filter((p) => isVisible(dock.state, p)))
    const seen = projectTabsSeen.current
    projectTabsSeen.current = { open, front }
    if (!docked || seen === null) return
    const raised = [...front].find((p) => !seen.front.has(p) && (p === 'main' || open.has(p)))
    // A close replaces the address, so Back never reopens the closed tab.
    const here = activeProjectId === null ? null : projectPanelId(activeProjectId)
    const closed = here !== null && seen.open.has(here) && !open.has(here)
    let to: string | null = null
    let toMain = false
    if (raised !== undefined && raised !== 'main') {
      const id = Number(raised.slice('project:'.length))
      to = projectTabHashes[id] ?? `/projects/${id}`
    } else if (closed || (raised === 'main' && here !== null)) {
      to = mainHash ?? '/'
      toMain = true
    }
    if (to === null || to === hash) return
    // Main's address put back after a close is not a request to show Main:
    // the route effect above would otherwise reveal it, opening a closed Main
    // on whatever page it last had (naru task 3091).
    if (toMain && raised !== 'main') bounced.current = true
    if (closed) window.location.replace(`#${to}`)
    else window.location.hash = `#${to}`
  }, [dock.state, docked, projectTabHashes, hash, mainHash, activeProjectId])
  const { data: statusTasks } = useFetch(
    () =>
      Promise.all([listTasks({ status: 'todo' }), listTasks({ status: 'in_progress' })]).then(
        ([todo, running]) => [...todo, ...running],
      ),
    'status-app-tasks',
    { pollMs: 5000 },
  )
  const { data: statusGit } = useFetch(() => getGitStatus(), 'status-app-git', { pollMs: 10000 })
  const statuses = useMemo(
    () => buildStatuses(statusTasks ?? [], statusGit ?? []),
    [statusTasks, statusGit],
  )
  const [creatingProject, setCreatingProject] = useState(false)
  const openNewProject = useCallback(() => setCreatingProject(true), [setCreatingProject])
  const openPalette = useCallback(() => setPaletteOpen(true), [])
  const closePanelsDrawer = useCallback(() => setPanelsDrawerOpen(false), [])
  // Which build am I looking at? No `pollMs`: a running server's version
  // cannot change, only a restarted one's. Pure decoration: no error branch,
  // and nothing renders until it lands (a placeholder would be noise).
  //
  // A restart at a new build (naru task 2656, `buildCheck.ts`): the commit the
  // page loaded with is kept, and the version is re-read on focus (useFetch),
  // on the tab becoming visible, and when LiveHub sees its stream reconnect.
  // A different commit shows the reload banner; nothing reloads by itself.
  const { data: naruVersion, refetch: refetchVersion } = useFetch(
    () => getNaruVersion(),
    'naru-version',
  )
  const [loadedCommit, setLoadedCommit] = useState<string | null>(null)
  if (loadedCommit === null && naruVersion) setLoadedCommit(naruVersion.commit)
  const buildStale = staleBuild(loadedCommit, naruVersion?.commit ?? null)
  useEffect(() => {
    publishStale(buildStale)
  }, [buildStale])
  useEffect(() => {
    const check = () => void refetchVersion()
    const onVisible = () => {
      if (!document.hidden) check()
    }
    document.addEventListener('visibilitychange', onVisible)
    const off = subscribeBuildCheck(check)
    return () => {
      document.removeEventListener('visibilitychange', onVisible)
      off()
    }
  }, [refetchVersion])

  // The inbox and its three sub-views (mesa task 845). One page, one fetch:
  // capture group 1 names the slice to show, and its absence is the "New"
  // triage queue, so the plain `#/inbox` URL every existing link uses still
  // lands where it always did.
  const inboxFilter = inboxFilterFromPath(pagePath)
  // Settings: global, above projects like the Inbox — the config file it edits
  // is per-machine, not per-project. The optional segment is the page's tab
  // (`settingsTab.ts`, mesa task 1140); anchored, so `/projects/<id>/settings`
  // below is never mistaken for it.
  const settingsMatch = /^\/settings(?:\/([^/]+))?$/.exec(pagePath)
  // Scripts: global too. A script may bind a project (whose `local_path` is
  // then the run's cwd), but it is not a project tab — an unbound one runs in
  // $HOME and belongs to no project at all.
  // `/runs/:id` is a sub-view of the same page, addressed rather than held in
  // component state: a detached run survives the tab, so reopening one has to
  // survive a reload too (mesa task 1224).
  //
  // Since mesa task 1676 it is no longer a page: the Library's Scripts tab
  // holds it (`libraryTab.ts`), and the old addresses redirect there (the
  // phone tier; on the dock tiers they are Library panel verbs, naru task 3039).
  const scriptsRedirect = legacyScriptsRedirect(pagePath)
  // Workflows overview: every workflow across all projects, global like
  // Scripts. Anchored, so `/projects/<id>/workflows` is never mistaken for it.
  const workflowsOverviewMatch = /^\/workflows$/.exec(pagePath)
  // One global (project-less) workflow, opened from the overview or Library.
  const globalWorkflowMatch = /^\/workflows\/(\d+)$/.exec(pagePath)
  // Library: global too, same reasoning as Scripts — a project-scoped item
  // binds a project, but the page itself is not a project tab.
  const libraryRoute = libraryRouteFromPath(pagePath)
  // Terminal is not resolved into `page` (see below) — it's a permanent
  // sibling mount alongside `main`/`AgentSidebar` (mesa task 396,
  // .scratch/arch.md §4.3), toggled via `visibility` so panes and their
  // websockets survive navigating away and back. This match only drives
  // that visibility toggle and the nav's active-link highlight.
  const terminalMatch = /^\/terminal$/.exec(pagePath)
  const agentWatcherMatch = /^\/agent-watcher$/.exec(pagePath)
  const systemMatch = /^\/system$/.exec(pagePath)
  // The Projects panel (naru task 2808): a verb on the dock tiers, a page on the phone.
  const projectsPanelMatch = /^\/projects$/.exec(pagePath)
  // Knowledge base viewer (naru task 1928): #/kb, and #/kb/<note path>.
  const kbMatch = /^\/kb(?:\/.+)?$/.exec(pagePath)
  // What ambient hears (naru task 2375): the nav's listening badge opens it.
  const ambientMatch = /^\/ambient$/.exec(pagePath)
  // Hidden UI-template gallery (naru task 1932): by address only, no nav entry.
  const templatesMatch = /^\/templates$/.exec(pagePath)
  // A plugin's page (naru task 3024, docs/plugins.md section 5): #/p/<id> and
  // #/p/<id>/<rest>, `rest` going to the frame as `naru.route`.
  const pluginMatch = parsePluginRoute(pagePath)
  const terminalActive = terminalMatch !== null
  // The CC Dashboard now lives in the `cc-dashboard` plugin: the retired
  // `#/cc…` addresses redirect, and the root decides its landing (`Landing`).
  const ccRedirect = ccRedirectHash(pageHash ?? '')
  const rootMatch = pagePath === '/'
  // The whiteboards a live session pushed (naru task 3025), moved out of the
  // CC session detail because they need the app's live routes.
  const liveBoardsMatch = /^\/live\/sessions\/(\d+)\/boards$/.exec(pagePath)
  // Every project view (`projectTabs.ts`): the project tab's views, also
  // the phone tier's page.
  const pageRoute = projectPageRoute(pagePath)
  const legacyTaskMatch = /^\/tasks\/(\d+)$/.exec(pagePath)
  // Remember the project route as the latest recent one for the header's
  // switcher (naru task 2805); ids that vanish later are skipped on read.
  useEffect(() => {
    if (activeProjectId !== null) recordRecent(activeProjectId)
  }, [activeProjectId])

  let page
  if (settingsMatch && !docked) {
    // ~/.mesa/config.json editor: no project frame, no active project. The
    // phone tier's page; the dock tiers show the Settings panel (naru task 3040).
    page = <SettingsView tab={settingsTabFromPath(path, detectNativeHost(window as unknown as Record<string, unknown>) !== null)} />
  } else if (scriptsRedirect !== null && !docked) {
    // The phone tier only: on the dock tiers `#/scripts…` is a Library panel verb (naru task 3039).
    page = <HashRedirect to={scriptsRedirect} />
  } else if (workflowsOverviewMatch && !docked) {
    // The phone tier's page; the dock tiers show the All workflows panel (naru task 3038).
    page = <WorkflowsOverview />
  } else if (globalWorkflowMatch) {
    page = <WorkflowBuilderView projectId={null} workflowId={Number(globalWorkflowMatch[1])} />
  } else if (libraryRoute && !docked) {
    // Three tabs: Claude Code items (synced against .claude), Scripts and a
    // read-only workflow list. Global: no project frame. The phone tier's
    // page; the dock tiers show the Library panel (naru task 3039).
    page = <LibraryView tab={libraryRoute.tab} runId={libraryRoute.runId} />
  } else if (kbMatch && !docked) {
    // The phone tier's page; the dock tiers show the Knowledge base panel (naru task 3037).
    page = <KbView notePath={kbPathFromRoute(pagePath)} />
  } else if (ambientMatch && !docked) {
    // The phone tier's page; the dock tiers show the Ambient panel (naru task 3036).
    page = <AmbientView />
  } else if (templatesMatch) {
    page = <TemplatesView />
  } else if (pluginMatch) {
    page = <PluginPage id={pluginMatch.id} rest={pluginMatch.rest} />
  } else if (projectsPanelMatch && !docked) {
    page = <ProjectsPanel active projects={allProjects ?? []} activeProjectId={null} onNewProject={openNewProject} />
  } else if (agentWatcherMatch && !docked) {
    // Global full-page timeline of every running agent: no project frame.
    page = <AgentWatcherView />
  } else if (systemMatch && !docked) {
    page = <SystemView />
  } else if (inboxFilter !== null && !docked) {
    // Global inbox: lives above projects, so it renders on its own (no project
    // frame) and carries no active project in the nav.
    page = <InboxView filter={inboxFilter} />
  } else if (ccRedirect !== null) {
    page = <HashRedirect to={ccRedirect} />
  } else if (rootMatch) {
    page = <Landing revealProjects={docked ? revealProjects : null} />
  } else if (liveBoardsMatch) {
    page = <LiveSessionBoardsPage liveSessionId={Number(liveBoardsMatch[1])} />
  } else if (pageRoute) {
    // Every project view, in place inside the project page frame (the phone
    // tier's page; on the dock tiers a project route opens its own tab,
    // naru task 3073, and main keeps the page it had).
    page = <ProjectTasksPage {...pageRoute} onProjectsChanged={() => setNavVersion((v) => v + 1)} />
  } else if (legacyTaskMatch) {
    page = <LegacyTaskRedirect taskId={Number(legacyTaskMatch[1])} />
  } else {
    page = <p className="muted placeholder">Select a project.</p>
  }

  return (
    <>
      <DoneToasts />
      {buildStale && (
        <div className="build-banner" role="status" aria-live="polite">
          <span className="build-banner-text">Naru updated</span>
          <button type="button" onClick={() => window.location.reload()}>
            Reload
          </button>
        </div>
      )}
      <header>
        <div className="header-left">
        <a className="brand" href="#/">
          <svg className="brand-mark" viewBox="0 0 64 64" role="img" aria-hidden="true">
            <g strokeLinecap="round">
              <g stroke="#07030f" strokeWidth="6" strokeOpacity="0.55">
                <line x1="8" y1="28" x2="8" y2="36" />
                <line x1="16" y1="21" x2="16" y2="43" />
                <line x1="24" y1="14" x2="24" y2="50" />
                <line x1="32" y1="8" x2="32" y2="56" />
                <line x1="40" y1="14" x2="40" y2="50" />
                <line x1="48" y1="21" x2="48" y2="43" />
                <line x1="56" y1="28" x2="56" y2="36" />
              </g>
              <g strokeWidth="4">
                <line x1="8" y1="28" x2="8" y2="36" stroke="#8a2bff" />
                <line x1="16" y1="21" x2="16" y2="43" stroke="#ff2bd6" />
                <line x1="24" y1="14" x2="24" y2="50" stroke="#2b8aff" />
                <line x1="32" y1="8" x2="32" y2="56" stroke="#29e6ff" />
                <line x1="40" y1="14" x2="40" y2="50" stroke="#2b8aff" />
                <line x1="48" y1="21" x2="48" y2="43" stroke="#ff2bd6" />
                <line x1="56" y1="28" x2="56" y2="36" stroke="#8a2bff" />
              </g>
              <g stroke="#f1e6ff" strokeWidth="1.2">
                <line x1="8" y1="28" x2="8" y2="36" />
                <line x1="16" y1="21" x2="16" y2="43" />
                <line x1="24" y1="14" x2="24" y2="50" />
                <line x1="32" y1="8" x2="32" y2="56" />
                <line x1="40" y1="14" x2="40" y2="50" />
                <line x1="48" y1="21" x2="48" y2="43" />
                <line x1="56" y1="28" x2="56" y2="36" />
              </g>
            </g>
          </svg>
          <span className="brand-text">
            Naru
            {naruVersion && (
              <span className="brand-version">v{naruVersion.version}</span>
            )}
          </span>
        </a>
        <ProjectSwitcher
          projects={allProjects ?? []}
          statuses={statuses}
          activeProjectId={activeProjectId}
          searchChord={chordLabel(shortestChord(keymap['command-palette']) ?? '')}
          onSearchAll={openPalette}
        />
        {activeProjectId !== null && (
          <HeaderGit git={statusGit?.find((g) => g.project_id === activeProjectId)?.git} />
        )}
        </div>
        {/* The right cluster (mesa task 857): the live conversation's controls
            sit beside the plan-limit chips, on every page. */}
        {docked && <DockBar dock={dock} locked={locked} />}
        {docked && <PluginDockSync setStore={dock.setStore} />}
        <div className="header-right">
          {!docked && (
          <button
            type="button"
            className="sidebar-toggle main-collapse-toggle"
            aria-label={mainCollapsed ? 'Expand main panel' : 'Collapse main panel'}
            title={mainCollapsed ? 'Expand main panel' : 'Collapse main panel'}
            aria-pressed={mainCollapsed}
            onClick={() => setMainCollapsed(!mainCollapsed)}
          >
            {mainCollapsed ? '▣' : '◧'}
          </button>
          )}
          {/* The header carries what the sidebar did (naru tasks 2805, 3173):
              the Ambient "listening" badge, the Inbox with its unread count
              and the way into the palette. The Inbox link is hidden on the
              phone tier, where the tab bar has the badge. */}
          {docked && <AmbientBadge active={ambientVisible} />}
          <a
            className={`header-inbox${(docked ? inboxVisible : inboxFilter !== null) ? ' active' : ''}`}
            href="#/inbox"
            title="Inbox"
          >
            Inbox
            {unread > 0 && <span className="inbox-badge">{unread}</span>}
          </a>
          <button
            type="button"
            className="header-hint"
            title="Go to a project, page or command"
            onClick={openPalette}
          >
            Go to
            <span className="header-hint-kbd">
              {chordLabel(shortestChord(keymap['command-palette']) ?? '')}
            </span>
          </button>
          {/* A `collapse-sidebars` turn moves both panels at once (task 859):
              the conversation asked for room, and "the sidebars" is the pair
              — docked, the left zone and the Agents panel; on the phone tier
              the two drawers, which the tab bar writes too. So the hub relays
              the request rather than owning it. */}
          <LiveHub
            slot={docked ? null : liveSlot}
            dock={liveDock}
            navCollapsed={docked ? !zoneOpen(dock.state, 'left') : !panelsDrawerOpen}
            agentsCollapsed={docked ? !agentsVisible : agentsCollapsed}
            activeProjectId={activeProjectId}
            onSidebars={(collapsed) => {
              // Docked, "the nav" is the left zone: fold or unfold it (a no-op
              // when it holds nothing, or a locked board would go off screen).
              if (docked) {
                dockUpdate(guardLocked(locked, (s) => (zoneState(s, 'left').collapsed === collapsed ? s : toggleZone(s, 'left'))))
                // "Closing the agents panel" is closing the panel, which
                // remembers its spot for the expand that follows.
                if (collapsed) hide('agents')
                else reveal('agents')
              } else {
                setPanelsDrawerOpen(!collapsed)
                setAgentsCollapsed(collapsed)
              }
            }}
          />
          <HeaderUsage />
        </div>
      </header>
      <div
        className={`shell-body${mainCollapsed && !docked ? ' main-collapsed' : ''}${docked ? ' docked' : ''}`}
      >
        {docked ? (
          <div className="dock-area" ref={dockAreaRef}>
            <DockLayout state={dock.state} update={dock.update} locked={locked} />
          </div>
        ) : (
          <>
        <div className="main-slot">
          {mainCollapsed && (
            <button
              type="button"
              className="main-rail"
              aria-label="Expand main panel"
              title="Expand main panel"
              onClick={() => setMainCollapsed(false)}
            >
              «
            </button>
          )}
          {/* Both panes are permanent siblings, never conditionally rendered —
              same invariant AgentSidebar's own collapse relies on. `main`'s
              content (`page`) keeps its existing per-route mount/unmount
              behavior; only the pane wrapper's visibility toggles alongside
              Terminal's, so navigating to/from Terminal never touches
              TerminalPage's own mounted state (arch.md §4.3). `page` itself
              is the portal below, shown here through the same stable host
              the dock uses, so crossing the phone breakpoint (a rotation)
              moves it rather than remounting it (naru task 2793). */}
          <div
            className={terminalActive ? 'main-slot-pane main-slot-pane-hidden' : 'main-slot-pane'}
          >
            <DockSlot panel="main" />
          </div>
          <div className={terminalActive ? 'main-slot-pane' : 'main-slot-pane main-slot-pane-hidden'}>
            <TerminalPage active={terminalActive} />
          </div>
        </div>
        {/* Where LiveHub portals its conversation panel (mesa task 887). The
            hub itself stays in the header — everything that makes it work is
            anchored there — but the panel is a right-hand sidebar, a sibling
            of the agents one, so the two can be open together, singly, or not
            at all. A slot rather than the panel itself because the state is
            all the hub's; `display: contents`, so the panel is the flex item
            and an empty slot takes no room. */}
        <div className="live-slot" ref={setLiveSlot} />
        <AgentSidebar
          liveSlot={liveSlot}
          collapsed={agentsCollapsed}
          onCollapsedChange={setAgentsCollapsed}
        />
          </>
        )}
        {/* Each dock panel renders once into its own stable host, which the
            dock moves between groups (`lib/dockHosts.ts`), so re-docking never
            remounts the page, the terminal's shells or the agents' panes. The
            conversation's two panels are portalled the same way by LiveHub. */}
        {createPortal(<main>{page}</main>, hostFor('main'))}
        {docked &&
          createPortal(<TerminalPage active={terminalVisible} />, hostFor('terminal'))}
        {docked &&
          terminalInstances.map((id) =>
            createPortal(
              <TerminalPage instance={id} active={isVisible(dock.state, id as PanelId)} />,
              hostFor(id as PanelId),
              id,
            ),
          )}
        {docked &&
          createPortal(
            <AgentSidebar
              docked
              collapsed={!agentsVisible}
              onCollapsedChange={(collapsed) => (collapsed ? hide('agents') : reveal('agents'))}
              agentTabs={agentTabs}
              onOpenAgentTab={openAgentTab}
              onCloseAgentTab={hide}
            />,
            hostFor('agents'),
          )}
        {docked &&
          customPanels(dock.state).map((id) =>
            createPortal(<CustomPanel panelKey={id.slice('panel:'.length)} onClose={() => hide(id)} />, hostFor(id), id),
          )}
        {docked &&
          pluginPanels(dock.state).map((id) =>
            createPortal(<PluginShell id={id.slice('plugin:'.length)} surface="panel" />, hostFor(id), id),
          )}
        {/* One per project tab (naru task 3073), on the view its address
            names; mounted only while shown, like the Inbox panel. Only the
            tab the address is on takes the create-task key. */}
        {docked &&
          projectPanels(dock.state).map((id) => {
            const pid = Number(id.slice('project:'.length))
            const r = projectPageRoute(splitHashQuery(projectTabHashes[pid] ?? `/projects/${pid}`).path)
            return createPortal(
              r && isVisible(dock.state, id) ? (
                <main>
                  <ProjectTasksPage
                    {...r}
                    keysActive={pid === activeProjectId}
                    onProjectsChanged={() => setNavVersion((v) => v + 1)}
                  />
                </main>
              ) : null,
              hostFor(id),
              id,
            )
          })}
        {docked &&
          createPortal(
            <WorkflowsPanel active={workflowsVisible} onOpen={(w) => openWorkflowTab(w, 'workflows')} />,
            hostFor('workflows'),
          )}
        {/* One per workflow tab (naru task 3091). Always mounted while open,
            like the Workflows panel's old in-place builder, so switching tabs
            keeps the canvas. */}
        {docked &&
          workflowPanels(dock.state).map((id) => {
            const wid = Number(id.slice('workflow:'.length))
            const tab = workflowTabs[wid]
            return createPortal(
              <div className="dock-workflows">
                <WorkflowBuilderView
                  projectId={tab?.projectId ?? null}
                  workflowId={wid}
                  onDeleted={() => hide(id)}
                  onBack={() => {
                    hide(id)
                    reveal(tab?.from ?? 'workflows-all')
                  }}
                />
              </div>,
              hostFor(id),
              id,
            )
          })}
        {docked &&
          createPortal(<AgentWatcherView active={watcherVisible} />, hostFor('watcher'))}
        {docked && createPortal(<SystemView active={systemVisible} />, hostFor('system'))}
        {docked && createPortal(<AudioAdminPanel active={audioVisible} />, hostFor('audio'))}
        {/* Mounted only while shown, like the Projects panel: a hidden Inbox
            neither polls nor publishes its live context. */}
        {docked &&
          createPortal(
            inboxVisible ? <InboxView filter={inboxPanelFilter} onFilter={setInboxPanelFilter} /> : null,
            hostFor('inbox'),
          )}
        {/* Mounted only while shown (naru task 3036): a hidden Ambient panel
            does not poll the audio server's log every second. */}
        {docked && createPortal(ambientVisible ? <AmbientView /> : null, hostFor('ambient'))}
        {/* Mounted only while shown (naru task 3078): a hidden Mic panel holds
            no microphone stream. */}
        {docked && createPortal(micVisible ? <MicPanel /> : null, hostFor('mic'))}
        {/* Mounted only while shown (naru task 3172). */}
        {docked &&
          createPortal(
            panelsVisible ? (
              <PanelsPanel
                state={dock.state}
                plugins={pluginPanelInfos}
                pages={pluginPageRows}
                unread={unread}
                focused={focusedPanel}
                focusSeq={panelsFocusSeq}
                onReveal={revealFromPanels}
              />
            ) : null,
            hostFor('panels'),
          )}
        {/* Mounted only while shown (naru task 3037); the open note is the
            panel's own state, so reading notes never moves the app's address. */}
        {docked &&
          createPortal(
            kbVisible ? <KbView notePath={kbPanelNote} onOpen={setKbPanelNote} /> : null,
            hostFor('kb'),
          )}
        {/* Mounted only while shown (naru task 3038): a hidden All workflows
            panel does not poll the workflow list. Opening a workflow opens its
            own tab (naru task 3091). */}
        {docked &&
          createPortal(
            workflowsAllVisible ? <WorkflowsOverview onOpen={(w) => openWorkflowTab(w, 'workflows-all')} /> : null,
            hostFor('workflows-all'),
          )}
        {/* Mounted only while shown (naru task 3039); the tab and the open run
            are the panel's own state, so the app's address never moves. */}
        {docked &&
          createPortal(
            libraryVisible ? (
              <LibraryView
                tab={libraryPanelRouteState.tab}
                runId={libraryPanelRouteState.runId}
                onOpenPanel={openCustomTab}
                onRoute={setLibraryPanelRoute}
              />
            ) : null,
            hostFor('library'),
          )}
        {/* Mounted only while shown (naru task 3040), so its voice and
            keyboard sections never run twice; the tab is the panel's own
            state, so switching tabs never moves the app's address. */}
        {docked &&
          createPortal(
            settingsVisible ? <SettingsView tab={settingsPanelTab} onTab={setSettingsPanelTab} /> : null,
            hostFor('settings'),
          )}
        {docked &&
          createPortal(
            <ProjectsPanel
              active={projectsVisible}
              projects={allProjects ?? []}
              activeProjectId={activeProjectId}
              onNewProject={openNewProject}
            />,
            hostFor('projects'),
          )}
        {/* Single always-mounted owner of every open leaf's PtyTerminal
            (mesa task 399, .scratch/arch.md §6.2), across BOTH AgentSidebar
            and TerminalPage — a permanent sibling, never inside `page` or
            conditionally rendered, same never-unmount invariant AgentSidebar
            itself already relies on. */}
        <PtyPool />
      </div>
      {/* Phone-tier only (hidden by CSS above 600px), outside `.shell-body`
          because it is `position: fixed` and must not participate in the
          shell's flex row. */}
      {!docked && panelsDrawerOpen && (
        <PanelsDrawer
          state={dock.state}
          plugins={phonePluginPanels}
          pages={pluginPageRows}
          unread={unread}
          onClose={closePanelsDrawer}
          onNavigate={() => setMainCollapsed(false)}
        />
      )}
      <PhoneTabBar
        activeProjectId={activeProjectId}
        inboxActive={inboxFilter !== null}
        unread={unread}
        navOpen={panelsDrawerOpen}
        agentsOpen={!agentsCollapsed}
        onNavOpenChange={setPanelsDrawerOpen}
        onAgentsOpenChange={(open) => setAgentsCollapsed(!open)}
      />
      {paletteOpen && (
        <CommandPalette
          onClose={() => setPaletteOpen(false)}
          projects={allProjects ?? []}
          statuses={statuses}
          onNewProject={openNewProject}
          onOpenDashboard={docked ? openDashboard : null}
          onOpenMark={docked ? openMark : null}
          onOpenPanels={docked ? openPanels : null}
        />
      )}
      {/* Hosted here, not in the sidebar, so "New project" works with the
          sidebar hidden; the sidebar refetches off `navVersion`. */}
      {creatingProject && (
        <CreateProjectModal
          onClose={() => setCreatingProject(false)}
          onCreated={() => {
            setCreatingProject(false)
            setNavVersion((v) => v + 1)
          }}
        />
      )}
    </>
  )
}

export default App
