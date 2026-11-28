import { useLayoutEffect, useMemo, useRef, useState } from 'react'
import {
  closePanel,
  dockToNav,
  isDockPanelId,
  isVisible,
  navDropIndex,
  PANEL_DRAG_MIME,
  panelEntries,
  panelLabel,
  pluginPanelId,
  type DockState,
  type BasePanelId,
  type PanelId,
} from '../dockLayout'
import { pluginHref } from '../lastView'
import { navRows } from '../plugins'
import { usePlugins } from '../pluginStore'
import * as dockHosts from '../lib/dockHosts'
import { beginPanelDrag, endPanelDrag, usePanelDrag } from '../lib/panelDrag'
import type { Update } from '../useDockStore'
import { DockSlot } from './DockSlot'

// The nav as a dock zone (mesa task 1574, docs/dock.md): the panels docked into
// the left navigation, and the slim rail the collapsed nav becomes.

type Locked = ReadonlySet<PanelId>

/** The nav zone: a vertical stack above the nav items, and a drop target for a
 *  dragged panel (the line shows where it will land). Empty and idle, it takes
 *  no room; mid-drag an empty zone shows a landing strip. */
export function NavZone({ state, update, locked }: { state: DockState; update: Update; locked: Locked }) {
  const dragging = usePanelDrag()
  const [at, setAt] = useState<number | null>(null)
  const ref = useRef<HTMLDivElement>(null)
  if (state.nav.length === 0 && dragging === null) return null

  function indexAt(y: number): number {
    const items = ref.current?.querySelectorAll<HTMLElement>('.nav-dock-item') ?? []
    return navDropIndex([...items].map((el) => el.getBoundingClientRect()), y)
  }

  return (
    <div
      ref={ref}
      className={`nav-dock${dragging !== null ? ' dragging' : ''}`}
      aria-label="Panels docked in the navigation"
      onDragOver={(e) => {
        if (!e.dataTransfer.types.includes(PANEL_DRAG_MIME)) return
        e.preventDefault()
        e.dataTransfer.dropEffect = 'move'
        const i = indexAt(e.clientY)
        if (i !== at) setAt(i)
      }}
      onDragLeave={(e) => {
        if (!e.currentTarget.contains(e.relatedTarget as Node | null)) setAt(null)
      }}
      onDrop={(e) => {
        const p = e.dataTransfer.getData(PANEL_DRAG_MIME)
        if (!isDockPanelId(p)) return
        e.preventDefault()
        const i = indexAt(e.clientY)
        setAt(null)
        endPanelDrag()
        update((s) => dockToNav(s, p, i))
      }}
    >
      {state.nav.map((p, i) => {
        const lock = locked.has(p)
        return (
          <div key={p} className="nav-dock-item" data-panel={p}>
            {at === i && <div className="nav-dock-line" />}
            <div
              className="nav-dock-head"
              draggable={!lock}
              onDragStart={(e) => beginPanelDrag(e, p)}
              onDragEnd={() => {
                endPanelDrag()
                setAt(null)
              }}
              title={lock ? 'Unsent ink on the board holds it in place' : `Drag ${panelLabel(p, state)} to rearrange`}
            >
              <span className="dock-grip" aria-hidden="true">
                ⠿
              </span>
              <span className="nav-dock-label">{panelLabel(p, state)}</span>
              {!lock && (
                <button
                  type="button"
                  className="nav-dock-close"
                  aria-label={`Close ${panelLabel(p, state)}`}
                  title={`Close ${panelLabel(p, state)}`}
                  onClick={() => update((s) => closePanel(s, p))}
                >
                  ×
                </button>
              )}
            </div>
            <div className="nav-dock-body">
              <DockSlot panel={p} />
            </div>
          </div>
        )
      })}
      {at === state.nav.length && <div className="nav-dock-line" />}
      {state.nav.length === 0 && <div className="nav-dock-empty">Dock a panel here</div>}
    </div>
  )
}

const RAIL_GLYPH: Record<BasePanelId, string> = {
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
}

/** The permanent orb at the top of the expanded nav (naru task 1798): no panel
 *  chrome, not dockable. Only a mount point: LiveHub portals the orb into the
 *  stable `nav-orb` host, so collapsing or expanding the nav never remounts it. */
export function NavOrb() {
  const ref = useRef<HTMLDivElement>(null)
  useLayoutEffect(() => {
    const slot = ref.current
    if (slot === null) return
    dockHosts.attach('nav-orb', slot)
    return () => dockHosts.release('nav-orb', slot)
  }, [])
  return <div className="nav-orb" ref={ref} />
}

/** The collapsed nav: the expand handle (the orb is hidden here), icons for the
 *  two nav links that matter most (the dashboard, the inbox with its unread
 *  count) and one small icon per other panel, dotted when open. */
export function NavRail({
  state,
  navCollapsed,
  unread,
  onReveal,
  onExpand,
}: {
  state: DockState
  navCollapsed: boolean
  unread: number
  onReveal: (p: PanelId) => void
  onExpand: () => void
}) {
  const { list: pluginList } = usePlugins()
  const pluginRows = useMemo(() => (pluginList === null ? [] : navRows(pluginList)), [pluginList])
  return (
    <>
      <button
        type="button"
        className="sidebar-toggle"
        aria-label="Expand sidebar"
        title="Expand sidebar"
        onClick={onExpand}
      >
        »
      </button>
      <div className="nav-rail">
        {/* The Inbox is a dock panel too (naru task 3035): `#/inbox` reveals
            it, so this one icon, with its badge, stands for it and the panel
            list below leaves it out. */}
        <a
          className={`nav-rail-icon${isVisible(state, 'inbox', navCollapsed) ? ' open' : ''}`}
          href="#/inbox"
          aria-label="Inbox"
          title="Inbox"
        >
          ✉
          {unread > 0 && <span className="nav-rail-badge">{unread}</span>}
        </a>
        <div className="nav-rail-sep" />
        {panelEntries(state, navCollapsed).filter((e) => e.id !== 'inbox').map((e) => (
          <button
            key={e.id}
            type="button"
            className={`nav-rail-icon${e.open ? ' open' : ''}`}
            aria-label={`${e.open ? 'Show' : 'Open'} ${e.label}`}
            title={`${e.label}${e.open ? '' : ' (closed)'}`}
            onClick={() => onReveal(e.id)}
          >
            {RAIL_GLYPH[e.id]}
          </button>
        ))}
        {/* A plugin's page, one icon each (naru task 3024): its initial, dotted
            like its nav row while it is not running. One with a dock panel
            opens the panel instead, marked open like the panels above (naru
            task 3033). */}
        {pluginRows.map((row) => (
          <a
            key={row.id}
            className={`nav-rail-icon nav-rail-plugin${row.panel && isVisible(state, pluginPanelId(row.id), navCollapsed) ? ' open' : ''}`}
            href={pluginHref(row.id)}
            aria-label={row.label}
            title={row.title}
            data-plugin={row.id}
            onClick={
              row.panel
                ? (e) => {
                    if (e.metaKey || e.ctrlKey || e.shiftKey || e.altKey) return
                    e.preventDefault()
                    onReveal(pluginPanelId(row.id))
                  }
                : undefined
            }
          >
            {Array.from(row.label)[0]?.toUpperCase() ?? '?'}
            {row.dot !== null && <span className={`plugin-dot plugin-dot-${row.dot} plugin-dot-rail`} aria-hidden="true" />}
          </a>
        ))}
      </div>
    </>
  )
}
