import { Fragment, useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState } from 'react'
import type { DragEvent, KeyboardEvent as ReactKeyboardEvent, MouseEvent as ReactMouseEvent } from 'react'
import {
  activateTab,
  activeLayout,
  closedPanels,
  newInstancePanels,
  closePanel,
  deleteLayout,
  missingBuiltins,
  moveLayout,
  dropPanel,
  isDockPanelId,
  PANEL_DRAG_MIME,
  panelFullLabel,
  panelLabel,
  renameLayout,
  resetLayout,
  restoreDefaultLayouts,
  revealPanel,
  saveAs,
  selectLayout,
  setRatios,
  dockToCenter,
  dockToZone,
  isPanelId,
  setZoneSize,
  fitZones,
  zoneMaxSize,
  RESIZE_STEP_PX,
  ZONE_IDS,
  ZONE_MAX_SIZE,
  ZONE_MIN_SIZE,
  DOCK_MIN_PANE_PX,
  guardLocked,
  RAIL_GLYPH,
  ZONE_ACTION,
  groupOf,
  treeOf,
  zoneOfGroup,
  zoneIconClick,
  zoneOpen,
  zonePanels,
  zoneState,
  zoneTree,
  toggleZone,
  type DockRoot,
  type DockState,
  type DropSpot,
  type PanelId,
  type TreeKey,
  type ZoneId,
  type ZoneRoom,
} from '../dockLayout'
import { chordLabel, shortestChord } from '../keymap'
import { useKeymap } from '../keymapStore'
import { axisPos, computeDropEdge, getNodeAtPath, type PaneNode } from '../lib/paneTree'
import { beginPanelDrag, endPanelDrag, usePanelDrag } from '../lib/panelDrag'
import { DockSlot } from './DockSlot'
import { dockPanelEntries } from '../plugins'
import { usePlugins } from '../pluginStore'
import type { Update, useDockStore } from '../useDockStore'

// What the pointer is over while a panel is dragged: the group and the spot.
type Over = { group: string; spot: DropSpot } | null

type Ctx = {
  state: DockState
  update: Update
  locked: ReadonlySet<PanelId>
  dragging: PanelId | null
  over: Over
  setOver: (o: Over) => void
  // The group filling the window (a tab title's double-click), or null.
  zen: string | null
  toggleZen: (group: string) => void
  onDragEnd: () => void
  onDividerDown: (tree: TreeKey, path: number[], i: number, o: 'row' | 'column', pos: number, el: HTMLElement) => void
  onDividerKey: (tree: TreeKey, path: number[], i: number, o: 'row' | 'column', dir: number, el: HTMLElement) => void
  keymap: ReturnType<typeof useKeymap>
  // The open zones' displayed sizes (`fitZones`) and the room they share with
  // the centre, null until the dock is first measured.
  shown: Partial<Record<ZoneId, number>>
  room: ZoneRoom | null
}

// Which Arrow key grows a zone and which shrinks it: the key moves its edge.
const ZONE_GROW_KEY: Record<ZoneId, string> = { left: 'ArrowRight', right: 'ArrowLeft', bottom: 'ArrowUp' }
const ZONE_SHRINK_KEY: Record<ZoneId, string> = { left: 'ArrowLeft', right: 'ArrowRight', bottom: 'ArrowDown' }

/** The room the centre and the open zones share (`ZoneRoom`): the dock less
 *  its gaps and the folded or empty zones' strips. */
function measureRoom(dock: HTMLElement): ZoneRoom {
  const gap = (el: Element | null, axis: 'columnGap' | 'rowGap') => (el ? parseFloat(getComputedStyle(el)[axis]) || 0 : 0)
  const strip = (z: ZoneId) => dock.querySelector<HTMLElement>(`.dock-strip[data-zone="${z}"]`)?.getBoundingClientRect()
  const col = dock.querySelector(':scope > .dock-zcol')
  const row = col?.querySelector(':scope > .dock-zrow') ?? null
  const box = dock.getBoundingClientRect()
  return {
    width: box.width - gap(dock, 'columnGap') - gap(row, 'columnGap') - (strip('left')?.width ?? 0) - (strip('right')?.width ?? 0),
    height: box.height - gap(col, 'rowGap') - (strip('bottom')?.height ?? 0),
  }
}

/** A lone panel's corner hot zone (naru task 3178): the cluster shows while a
 *  mouse is within this many px of the group's top and right edges. */
const LONE_CORNER_W = 160
const LONE_CORNER_H = 48

const ZONE_NAME: Record<ZoneId, string> = { left: 'Left', right: 'Right', bottom: 'Bottom' }

/** A zone strip's glyph for a panel: the rail's for a built-in, else the
 *  label's first letter. */
function panelGlyph(p: PanelId, state: DockState): string {
  return isPanelId(p) ? RAIL_GLYPH[p] : (Array.from(panelLabel(p, state))[0]?.toUpperCase() ?? '?')
}

const SPOT_LABEL: Record<DropSpot, string> = {
  left: 'Split left',
  right: 'Split right',
  top: 'Split top',
  bottom: 'Split bottom',
  center: 'Stack as tab',
}

/** The installed plugins' dock panels, from the shared plugin list (naru task
 *  3024); none until the first answer. */
function usePluginPanels() {
  const { list } = usePlugins()
  return useMemo(() => (list === null ? [] : dockPanelEntries(list)), [list])
}

function DockGroupView({ id, ratio, ctx }: { id: string; ratio: number; ctx: Ctx }) {
  const group = ctx.state.groups[id]
  const ref = useRef<HTMLDivElement>(null)
  // A lone panel's corner cluster shows only while a mouse is in the group's
  // top-right corner or over the cluster itself (naru task 3178).
  const [corner, setCorner] = useState(false)
  useEffect(() => {
    if (!corner) return
    // Leaving through an iframe (a board) never fires the group's
    // pointerleave here, so the next move anywhere outside clears it.
    const away = (e: PointerEvent) => {
      if (!ref.current?.contains(e.target as Node)) setCorner(false)
    }
    window.addEventListener('pointermove', away)
    return () => window.removeEventListener('pointermove', away)
  }, [corner])
  const isLone = group?.tabs.length === 1
  useEffect(() => {
    const el = ref.current
    if (!isLone || el === null) return
    // Native listeners: a panel's content is portaled into its slot (see
    // DockSlot), so React's pointer events never bubble up to this group.
    const track = (e: PointerEvent) => {
      if (e.pointerType === 'touch') return
      const rect = el.getBoundingClientRect()
      const target = e.target as HTMLElement
      // An iframe (a board, a custom panel) swallows every move inside it,
      // so over one the whole panel counts as the corner, as before 3178.
      setCorner(
        target.tagName === 'IFRAME' ||
          target.closest('.dock-lone') !== null ||
          (rect.right - e.clientX <= LONE_CORNER_W && e.clientY - rect.top <= LONE_CORNER_H),
      )
    }
    const leave = () => setCorner(false)
    el.addEventListener('pointermove', track)
    el.addEventListener('pointerover', track)
    el.addEventListener('pointerleave', leave)
    return () => {
      el.removeEventListener('pointermove', track)
      el.removeEventListener('pointerover', track)
      el.removeEventListener('pointerleave', leave)
      setCorner(false)
    }
  }, [isLone])
  if (!group) return null
  // A zone's fold button sits on its top-right group's tab strip, the end of
  // the zone's header row however it is split.
  const zone = zoneOfGroup(id)
  const fold = zone !== null && topRightLeaf(zoneTree(ctx.state, zone)) === id ? zone : null
  // A group showing a locked panel (a board holding unsent ink) takes no
  // drops either: stacking over it would take it off screen mid-stroke.
  const frozen = ctx.locked.has(group.active)
  const shielded = ctx.dragging !== null && !frozen
  const spot = ctx.over?.group === id ? ctx.over.spot : null
  const lone = group.tabs.length === 1 ? group.tabs[0] : null

  function pointerSpot(e: DragEvent): DropSpot {
    const rect = ref.current!.getBoundingClientRect()
    return computeDropEdge({ x: e.clientX, y: e.clientY }, rect) ?? 'center'
  }

  return (
    <div
      ref={ref}
      className={`dock-group${ctx.zen === id ? ' dock-group-zen' : ''}${lone !== null ? ' dock-group-lone' : ''}${lone !== null && corner ? ' dock-group-corner' : ''}`}
      style={{ flexGrow: ratio, flexBasis: 0, minWidth: 0, minHeight: 0 }}
      data-group={id}
      // Covered by a zen group: out of reach of focus and typing too.
      inert={ctx.zen !== null && ctx.zen !== id}
    >
      {lone !== null ? (
        // A lone panel has no tab strip (naru task 3176): its grip, name and
        // close sit on the top edge's right end (task 3180), shown while the
        // mouse is in that corner (task 3178) or focus is inside.
        <div className="dock-lone">
          <div
            className="dock-lone-handle"
            role="button"
            aria-label={`Drag ${panelFullLabel(lone, ctx.state)} to rearrange`}
            tabIndex={0}
            draggable={!ctx.locked.has(lone) && ctx.zen === null}
            onDoubleClick={() => ctx.toggleZen(id)}
            onDragStart={(e) => beginPanelDrag(e, lone)}
            onDragEnd={ctx.onDragEnd}
            title={ctx.locked.has(lone) ? 'Unsent ink on the board holds it in place' : `Drag ${panelFullLabel(lone, ctx.state)} to rearrange`}
          >
            <span className="dock-grip" aria-hidden="true">
              ⠿
            </span>
            <span className="dock-tab-label">{panelLabel(lone, ctx.state)}</span>
          </div>
          {!ctx.locked.has(lone) && (
            <button
              type="button"
              className="dock-tab-close"
              aria-label={`Close ${panelLabel(lone, ctx.state)}`}
              title={`Close ${panelLabel(lone, ctx.state)}`}
              onClick={() => ctx.update((s) => closePanel(s, lone))}
            >
              ×
            </button>
          )}
          {fold !== null && <ZoneFold zone={fold} ctx={ctx} />}
        </div>
      ) : (
        <div className="dock-tabs" role="tablist">
          {group.tabs.map((t) => {
            const lock = ctx.locked.has(t)
            return (
              <div
                key={t}
                role="tab"
                aria-selected={t === group.active}
                className={`dock-tab${t === group.active ? ' active' : ''}`}
                // No drags while zen: a drop would rearrange the layout unseen.
                draggable={!lock && ctx.zen === null}
                onClick={() => ctx.update((s) => activateTab(s, id, t))}
                onDoubleClick={(e) => {
                  if ((e.target as HTMLElement).closest('.dock-tab-close')) return
                  ctx.toggleZen(id)
                }}
                onDragStart={(e) => beginPanelDrag(e, t)}
                onDragEnd={ctx.onDragEnd}
                title={lock ? 'Unsent ink on the board holds it in place' : `Drag ${panelFullLabel(t, ctx.state)} to rearrange`}
              >
                <span className="dock-grip" aria-hidden="true">
                  ⠿
                </span>
                <span className="dock-tab-label">{panelLabel(t, ctx.state)}</span>
                {!lock && (
                  <button
                    type="button"
                    className="dock-tab-close"
                    aria-label={`Close ${panelLabel(t, ctx.state)}`}
                    title={`Close ${panelLabel(t, ctx.state)}`}
                    onClick={(e) => {
                      e.stopPropagation()
                      ctx.update((s) => closePanel(s, t))
                    }}
                  >
                    ×
                  </button>
                )}
              </div>
            )
          })}
          {fold !== null && <ZoneFold zone={fold} ctx={ctx} />}
        </div>
      )}
      <div className="dock-body">
        {group.tabs.map((t) => (
          <DockSlot key={t} panel={t} active={t === group.active} />
        ))}
      </div>
      {/* While a panel is dragged, a transparent shield over the whole group:
          an iframe (a board) or xterm underneath would otherwise swallow the
          dragover and the drop never reach us. It also draws the drop zones. */}
      {shielded && (
        <div
          className="dock-shield"
          onDragEnter={(e) => {
            if (e.dataTransfer.types.includes(PANEL_DRAG_MIME)) e.preventDefault()
          }}
          onDragOver={(e) => {
            if (!e.dataTransfer.types.includes(PANEL_DRAG_MIME)) return
            e.preventDefault()
            e.dataTransfer.dropEffect = 'move'
            const s = pointerSpot(e)
            if (ctx.over?.group !== id || ctx.over.spot !== s) ctx.setOver({ group: id, spot: s })
          }}
          onDragLeave={(e) => {
            if (!e.currentTarget.contains(e.relatedTarget as Node | null)) ctx.setOver(null)
          }}
          onDrop={(e) => {
            const p = e.dataTransfer.getData(PANEL_DRAG_MIME)
            if (!isDockPanelId(p)) return
            e.preventDefault()
            const s = pointerSpot(e)
            ctx.onDragEnd()
            ctx.update((st) => dropPanel(st, p, id, s))
          }}
        >
          {spot !== null && (
            <div className={`dock-zone dock-zone-${spot}`}>
              <span>{SPOT_LABEL[spot]}</span>
            </div>
          )}
        </div>
      )}
    </div>
  )
}

function topRightLeaf(n: PaneNode<'group'>): string | null {
  if (n.kind === 'leaf') return n.id
  const c = n.orientation === 'row' ? n.children[n.children.length - 1] : n.children[0]
  return c === undefined ? null : topRightLeaf(c.node)
}

/** The fold button at the end of an open zone's tab strip, with its chord. */
function ZoneFold({ zone, ctx }: { zone: ZoneId; ctx: Ctx }) {
  const chord = chordLabel(shortestChord(ctx.keymap[ZONE_ACTION[zone]]) ?? '')
  return (
    <button
      type="button"
      className="dock-zone-fold"
      aria-label={`Fold the ${zone} zone`}
      title={`Fold the ${zone} zone${chord ? ` (${chord})` : ''}`}
      onClick={() => ctx.update(guardLocked(ctx.locked, (s) => toggleZone(s, zone)))}
    >
      {chord && <kbd>{chord}</kbd>}
      <span aria-hidden="true">{zone === 'bottom' ? '⌄' : zone === 'left' ? '‹' : '›'}</span>
    </button>
  )
}

/**
 * One edge zone (naru task 3131, "Edge zones" in docs/dock.md). Open, it is
 * its split tree of tab groups (naru task 3132) at its saved size with a
 * resize edge toward the centre;
 * folded or empty, it is an icon strip — one icon per panel, a click opening
 * the zone on it — and the strip is a drop target while a panel is dragged.
 */
function DockZone({ zone, ctx }: { zone: ZoneId; ctx: Ctx }) {
  const [hover, setHover] = useState(false)
  const panels = zonePanels(ctx.state, zone)
  const { size: saved, collapsed } = zoneState(ctx.state, zone)
  // Shown size, which may be less than the saved one to keep the centre usable.
  const size = ctx.shown[zone] ?? saved
  const max = ctx.room === null ? ZONE_MAX_SIZE : Math.min(ZONE_MAX_SIZE, zoneMaxSize(zone, ctx.shown, ctx.room))
  // A resize takes the zone from its shown size; a facing side zone shown
  // shrunk is saved at its shown size too, or `fitZones` would rescale the
  // pair and the edge would not follow the pointer.
  const other: ZoneId | null = zone === 'left' ? 'right' : zone === 'right' ? 'left' : null
  const otherShown = other === null ? undefined : ctx.shown[other]
  const resize = (s: DockState, next: number) => {
    const pinned = other !== null && otherShown !== undefined && otherShown !== zoneState(s, other).size ? setZoneSize(s, other, otherShown) : s
    return setZoneSize(pinned, zone, Math.min(max, next))
  }
  // A panel is in front when it is its own group's front tab.
  const front = (p: PanelId) => {
    const g = groupOf(ctx.state, p)
    return g !== null && ctx.state.groups[g].active === p
  }
  const chord = chordLabel(shortestChord(ctx.keymap[ZONE_ACTION[zone]]) ?? '')
  const vertical = zone !== 'bottom'

  function onResizeDown(e: ReactMouseEvent) {
    e.preventDefault()
    const start = vertical ? e.clientX : e.clientY
    const sign = zone === 'left' ? 1 : -1
    const onMove = (m: MouseEvent) => {
      const pos = vertical ? m.clientX : m.clientY
      ctx.update((s) => resize(s, size + sign * (pos - start)))
    }
    const onUp = () => {
      document.removeEventListener('mousemove', onMove)
      document.removeEventListener('mouseup', onUp)
      document.body.classList.remove('dock-resizing')
    }
    document.addEventListener('mousemove', onMove)
    document.addEventListener('mouseup', onUp)
    document.body.classList.add('dock-resizing')
  }

  function onResizeKey(e: ReactKeyboardEvent) {
    if (e.altKey || e.ctrlKey || e.metaKey || e.shiftKey) return
    const step = e.key === ZONE_GROW_KEY[zone] ? RESIZE_STEP_PX : e.key === ZONE_SHRINK_KEY[zone] ? -RESIZE_STEP_PX : 0
    if (step === 0) return
    e.preventDefault()
    e.stopPropagation()
    if (Math.min(max, size + step) === size) return
    ctx.update((s) => resize(s, size + step))
  }

  if (zoneOpen(ctx.state, zone)) {
    return (
      <div
        className={`dock-edge dock-edge-${zone} dock-edge-open`}
        data-zone={zone}
        style={vertical ? { width: size } : { height: size }}
      >
        <div
          className={`dock-edge-resize dock-edge-resize-${zone}`}
          role="separator"
          aria-orientation={vertical ? 'vertical' : 'horizontal'}
          aria-label={`Resize the ${zone} zone`}
          tabIndex={0}
          aria-valuenow={size}
          aria-valuemin={Math.min(ZONE_MIN_SIZE[zone], size)}
          aria-valuemax={Math.max(size, max)}
          onMouseDown={onResizeDown}
          onKeyDown={onResizeKey}
        />
        <DockSplitView node={zoneTree(ctx.state, zone)} path={[]} tree={zone} ctx={ctx} />
      </div>
    )
  }

  return (
    <div
      className={`dock-edge dock-edge-${zone} dock-strip${hover && ctx.dragging !== null ? ' dock-strip-over' : ''}${ctx.dragging !== null ? ' dock-strip-target' : ''}`}
      data-zone={zone}
      role="toolbar"
      aria-label={`${ZONE_NAME[zone]} dock zone`}
      onDragEnter={(e) => {
        if (e.dataTransfer.types.includes(PANEL_DRAG_MIME)) e.preventDefault()
      }}
      onDragOver={(e) => {
        if (!e.dataTransfer.types.includes(PANEL_DRAG_MIME)) return
        e.preventDefault()
        e.dataTransfer.dropEffect = 'move'
        if (!hover) setHover(true)
      }}
      onDragLeave={(e) => {
        if (!e.currentTarget.contains(e.relatedTarget as Node | null)) setHover(false)
      }}
      onDrop={(e) => {
        const p = e.dataTransfer.getData(PANEL_DRAG_MIME)
        setHover(false)
        if (!isDockPanelId(p)) return
        e.preventDefault()
        ctx.onDragEnd()
        ctx.update((st) => dockToZone(st, p, zone))
      }}
    >
      {panels.map((p) => (
        <button
          key={p}
          type="button"
          className={`dock-strip-icon${front(p) ? ' front' : ''}`}
          draggable={!ctx.locked.has(p) && ctx.zen === null}
          onDragStart={(e) => beginPanelDrag(e, p)}
          onDragEnd={ctx.onDragEnd}
          aria-label={`Open ${panelFullLabel(p, ctx.state)} in the ${zone} zone`}
          title={panelFullLabel(p, ctx.state)}
          onClick={() => ctx.update(guardLocked(ctx.locked, (s) => zoneIconClick(s, zone, p)))}
        >
          {panelGlyph(p, ctx.state)}
        </button>
      ))}
      {panels.length === 0 && ctx.dragging !== null && <span className="dock-strip-drop">Drop to dock</span>}
      <span className="dock-strip-hint" title={collapsed && panels.length > 0 ? `${ZONE_NAME[zone]} zone folded` : `${ZONE_NAME[zone]} zone`}>
        <span>{ZONE_NAME[zone]}</span>
        {chord && <kbd>{chord}</kbd>}
      </span>
    </div>
  )
}

// Module scope, like `ProjectSplitView`: a divider drag re-renders this tree
// many times a second, and a component defined in the re-rendering parent
// would get a new identity each time and remount every group.
function DockSplitView({ node, path, tree, ctx }: { node: DockRoot; path: number[]; tree: TreeKey; ctx: Ctx }) {
  const ref = useRef<HTMLDivElement>(null)
  return (
    <div ref={ref} className={`dock-split dock-split-${node.orientation}`}>
      {node.children.map((child, i) => (
        <Fragment key={child.node.id}>
          {/* A zen group leaves the flow; this holds its place so nothing
              behind it reflows (an xterm there would resize its shells). */}
          {ctx.zen === child.node.id && <div style={{ flexGrow: child.ratio, flexBasis: 0 }} />}
          {child.node.kind === 'leaf' ? (
            <DockGroupView id={child.node.id} ratio={child.ratio} ctx={ctx} />
          ) : (
            <div className="dock-split-wrap" style={{ flexGrow: child.ratio, flexBasis: 0 }}>
              <DockSplitView node={child.node} path={[...path, i]} tree={tree} ctx={ctx} />
            </div>
          )}
          {i < node.children.length - 1 && (
            <div
              className={`dock-divider dock-divider-${node.orientation}`}
              role="separator"
              aria-orientation={node.orientation === 'row' ? 'vertical' : 'horizontal'}
              aria-label="Resize the split"
              tabIndex={0}
              // The first neighbour's share of the pair, in percent.
              aria-valuenow={Math.round((100 * child.ratio) / (child.ratio + node.children[i + 1].ratio))}
              aria-valuemin={0}
              aria-valuemax={100}
              onKeyDown={(e) => {
                if (e.altKey || e.ctrlKey || e.metaKey || e.shiftKey) return
                const back = node.orientation === 'row' ? 'ArrowLeft' : 'ArrowUp'
                const fwd = node.orientation === 'row' ? 'ArrowRight' : 'ArrowDown'
                const dir = e.key === fwd ? 1 : e.key === back ? -1 : 0
                if (dir === 0) return
                e.preventDefault()
                e.stopPropagation()
                if (ref.current) ctx.onDividerKey(tree, path, i, node.orientation, dir, ref.current)
              }}
              onMouseDown={(e) => {
                e.preventDefault()
                if (ref.current) ctx.onDividerDown(tree, path, i, node.orientation, axisPos(e, node.orientation), ref.current)
              }}
            >
              <span className="dock-divider-knob" />
            </div>
          )}
        </Fragment>
      ))}
    </div>
  )
}

/**
 * The dock: the split tree of tab groups (mesa task 1567, docs/dock.md). Each
 * group is a tab strip over the slot showing its front panel; a tab drag lights
 * drop zones over the group under the pointer.
 */
export function DockLayout({
  state,
  update,
  locked,
}: {
  state: DockState
  update: Update
  locked: ReadonlySet<PanelId>
}) {
  const dragging = usePanelDrag()
  const plugins = usePluginPanels()
  const keymap = useKeymap()
  const [over, setOver] = useState<Over>(null)
  // View-only, never dock state: the arrangement underneath is untouched, so
  // leaving zen restores it exactly. A group that has since gone (closed, a
  // layout switch) simply ends it.
  const [zenGroup, setZenGroup] = useState<string | null>(null)
  // A zone's group stays in `groups` while folded, but nothing of it renders:
  // zen on it ends with the fold, or the covered groups would stay inert.
  const zenZone = zenGroup !== null ? zoneOfGroup(zenGroup) : null
  const zen = zenGroup !== null && state.groups[zenGroup] && (zenZone === null || zoneOpen(state, zenZone)) ? zenGroup : null
  // Cleared, not just ignored: preset layouts share group ids (`g-main`), so a
  // stale id would lift a group again after a reset or a layout switch.
  if (zenGroup !== null && zen === null) setZenGroup(null)
  const toggleZen = useCallback((g: string) => setZenGroup((z) => (z === g ? null : g)), [])
  // The room the open zones share with the centre, measured on every resize
  // of the dock and whenever a zone opens or folds (a strip comes or goes).
  const dockRef = useRef<HTMLDivElement>(null)
  const [room, setRoom] = useState<ZoneRoom | null>(null)
  const openKey = ZONE_IDS.map((z) => (zoneOpen(state, z) ? 1 : 0)).join('')
  useLayoutEffect(() => {
    const el = dockRef.current
    if (!el) return
    const measure = () => {
      const next = measureRoom(el)
      setRoom((r) => (r !== null && r.width === next.width && r.height === next.height ? r : next))
    }
    measure()
    const ro = new ResizeObserver(measure)
    ro.observe(el)
    return () => ro.disconnect()
  }, [openKey])
  const open: Partial<Record<ZoneId, number>> = {}
  for (const z of ZONE_IDS) if (zoneOpen(state, z)) open[z] = zoneState(state, z).size
  const shown = room === null ? open : fitZones(open, room)
  const [divider, setDivider] = useState<null | {
    tree: TreeKey
    path: number[]
    i: number
    orientation: 'row' | 'column'
    startPos: number
    startA: number
    startB: number
    size: number
  }>(null)

  // The shield goes up a tick after the drag starts (`lib/panelDrag.ts`, shared
  // with the nav zone and the Panels list, which drag panels too).
  const onDragEnd = useCallback(() => {
    endPanelDrag()
    setOver(null)
  }, [])

  // Same math as the other pane surfaces' dividers: a pixel delta becomes a
  // ratio delta against the two neighbours' combined ratio.
  useEffect(() => {
    if (!divider) return
    const onMove = (e: MouseEvent) => {
      if (divider.size <= 0) return
      const sum = divider.startA + divider.startB
      const delta = ((axisPos(e, divider.orientation) - divider.startPos) / divider.size) * sum
      const min = (DOCK_MIN_PANE_PX / divider.size) * sum
      const a = Math.min(sum - min, Math.max(min, divider.startA + delta))
      update((s) => {
        const node = getNodeAtPath(treeOf(s, divider.tree), divider.path)
        if (node.kind !== 'split') return s
        const ratios = node.children.map((c) => c.ratio)
        ratios[divider.i] = a
        ratios[divider.i + 1] = sum - a
        return setRatios(s, divider.path, ratios, divider.tree)
      })
    }
    const onUp = () => setDivider(null)
    document.addEventListener('mousemove', onMove)
    document.addEventListener('mouseup', onUp)
    document.body.classList.add('dock-resizing')
    return () => {
      document.removeEventListener('mousemove', onMove)
      document.removeEventListener('mouseup', onUp)
      document.body.classList.remove('dock-resizing')
    }
  }, [divider, update])

  const ctx: Ctx = {
    state,
    update,
    locked,
    dragging,
    over,
    setOver,
    zen,
    toggleZen,
    onDragEnd,
    keymap,
    shown,
    room,
    onDividerKey: (tree, path, i, orientation, dir, el) => {
      const rect = el.getBoundingClientRect()
      const size = orientation === 'row' ? rect.width : rect.height
      if (size <= 0) return
      update((s) => {
        const node = getNodeAtPath(treeOf(s, tree), path)
        if (node.kind !== 'split') return s
        const ratios = node.children.map((c) => c.ratio)
        // px against the split's size (all its children's ratios), each of
        // the pair floored at DOCK_MIN_PANE_PX.
        const total = ratios.reduce((t, r) => t + r, 0)
        const sum = ratios[i] + ratios[i + 1]
        const min = Math.min(sum / 2, (DOCK_MIN_PANE_PX / size) * total)
        const a = Math.min(sum - min, Math.max(min, ratios[i] + ((dir * RESIZE_STEP_PX) / size) * total))
        ratios[i] = a
        ratios[i + 1] = sum - a
        return setRatios(s, path, ratios, tree)
      })
    },
    onDividerDown: (tree, path, i, orientation, startPos, el) => {
      const node = getNodeAtPath(treeOf(state, tree), path)
      if (node.kind !== 'split') return
      const rect = el.getBoundingClientRect()
      setDivider({
        tree,
        path,
        i,
        orientation,
        startPos,
        startA: node.children[i].ratio,
        startB: node.children[i + 1].ratio,
        size: orientation === 'row' ? rect.width : rect.height,
      })
    },
  }

  // The centre: the split tree, or — every group of it gone — a list of the
  // closed panels that also takes a dragged one (`dockToCenter`).
  const center =
    state.tree.children.length === 0 ? (
      <div
        className={`dock-empty${dragging !== null ? ' dock-empty-target' : ''}`}
        onDragEnter={(e) => {
          if (e.dataTransfer.types.includes(PANEL_DRAG_MIME)) e.preventDefault()
        }}
        onDragOver={(e) => {
          if (!e.dataTransfer.types.includes(PANEL_DRAG_MIME)) return
          e.preventDefault()
          e.dataTransfer.dropEffect = 'move'
        }}
        onDrop={(e) => {
          const p = e.dataTransfer.getData(PANEL_DRAG_MIME)
          if (!isDockPanelId(p)) return
          e.preventDefault()
          onDragEnd()
          update((s) => dockToCenter(s, p))
        }}
      >
        <p className="muted">{dragging !== null ? 'Drop here' : 'No panel in the centre.'}</p>
        <div className="dock-empty-list">
          {closedPanels(state, plugins).map((p) => (
            <button key={p} type="button" onClick={() => update((s) => revealPanel(s, p))}>
              Open {panelLabel(p, state)}
            </button>
          ))}
        </div>
      </div>
    ) : (
      <DockSplitView node={state.tree} path={[]} tree="center" ctx={ctx} />
    )
  return (
    <div ref={dockRef} className="dock dock-zoned">
      <DockZone zone="left" ctx={ctx} />
      <div className="dock-zcol">
        <div className="dock-zrow">
          <div className="dock-center">{center}</div>
          <DockZone zone="right" ctx={ctx} />
        </div>
        <DockZone zone="bottom" ctx={ctx} />
      </div>
    </div>
  )
}

/**
 * The header's layout strip: the saved layouts as a switcher, a "+" that saves
 * the current arrangement under a name, and the panels menu — the closed
 * panels only, which is how one comes back (click, or drag it where it goes).
 */
export function DockBar({
  dock,
  locked,
}: {
  dock: ReturnType<typeof useDockStore>
  locked: ReadonlySet<PanelId>
}) {
  const { store, setStore, state, update } = dock
  const [naming, setNaming] = useState<string | null>(null)
  const [menuOpen, setMenuOpen] = useState(false)
  // A row of the menu is being dragged out: the menu is hidden, not closed.
  const [menuDrag, setMenuDrag] = useState(false)
  // The per-layout menu (right-click a layout, or its ⋮ button) and the layout
  // being renamed in place.
  const [layoutMenu, setLayoutMenu] = useState<string | null>(null)
  const [renaming, setRenaming] = useState<{ id: string; value: string; invalid?: boolean } | null>(null)
  const layoutMenuRef = useRef<HTMLDivElement>(null)
  const menuRef = useRef<HTMLDivElement>(null)
  const current = activeLayout(store)
  const plugins = usePluginPanels()
  const closed = useMemo(() => closedPanels(state, plugins), [state, plugins])
  // Under the closed panels, a new instance of each multi-instance kind already
  // open (naru task 3071: "Terminal 2"), opened or dragged like a closed one.
  const rows = useMemo(() => [...closed, ...newInstancePanels(state)], [closed, state])
  // Unsent ink pins the board in place, so the arrangement may not change
  // under it: no switching, saving or resetting while it is held.
  const frozen = locked.size > 0

  // Ink arriving while a layout menu or rename is open closes it, so nothing in
  // either can still change the arrangement under the held board (adjusted
  // during render, not in an effect).
  if (frozen && (layoutMenu !== null || renaming !== null)) {
    setLayoutMenu(null)
    setRenaming(null)
  }

  useEffect(() => {
    if (!menuOpen) return
    const onDown = (e: MouseEvent) => {
      if (menuRef.current && !menuRef.current.contains(e.target as Node)) setMenuOpen(false)
    }
    const onKey = (e: KeyboardEvent) => {
      if (e.key === 'Escape') setMenuOpen(false)
    }
    document.addEventListener('mousedown', onDown)
    document.addEventListener('keydown', onKey)
    return () => {
      document.removeEventListener('mousedown', onDown)
      document.removeEventListener('keydown', onKey)
    }
  }, [menuOpen])

  // A drop that opens the dragged panel removes its row, so the row's own
  // dragend never fires; the drop reaches the document (nothing stops it), which
  // is where the hidden menu is finally closed.
  useEffect(() => {
    if (!menuDrag) return
    const done = () => {
      endPanelDrag()
      setMenuDrag(false)
      setMenuOpen(false)
    }
    document.addEventListener('drop', done)
    return () => document.removeEventListener('drop', done)
  }, [menuDrag])

  useEffect(() => {
    if (layoutMenu === null) return
    const onDown = (e: MouseEvent) => {
      if (layoutMenuRef.current && !layoutMenuRef.current.contains(e.target as Node)) setLayoutMenu(null)
    }
    const onKey = (e: KeyboardEvent) => {
      if (e.key === 'Escape') setLayoutMenu(null)
    }
    document.addEventListener('mousedown', onDown)
    document.addEventListener('keydown', onKey)
    return () => {
      document.removeEventListener('mousedown', onDown)
      document.removeEventListener('keydown', onKey)
    }
  }, [layoutMenu])

  const menuTarget = store.layouts.find((l) => l.id === layoutMenu) ?? null
  const menuIndex = menuTarget === null ? -1 : store.layouts.indexOf(menuTarget)
  const canRestore = missingBuiltins(store).length > 0

  return (
    <div className="dock-bar" role="group" aria-label="Saved layouts">
      <div className="dock-presets">
        {store.layouts.map((l) =>
          renaming?.id === l.id ? (
            <input
              key={l.id}
              className="dock-name-input"
              autoFocus
              value={renaming.value}
              aria-label={`Rename layout ${l.name}`}
              aria-invalid={renaming.invalid ? 'true' : undefined}
              disabled={frozen}
              onChange={(e) => setRenaming({ id: l.id, value: e.target.value })}
              onBlur={() => setRenaming(null)}
              onKeyDown={(e) => {
                if (e.key === 'Escape') setRenaming(null)
                if (e.key === 'Enter') {
                  // An empty or duplicate name leaves the store as it was: keep
                  // the input open, marked, rather than losing what was typed.
                  if (renameLayout(store, l.id, renaming.value) === store) {
                    setRenaming({ ...renaming, invalid: true })
                    return
                  }
                  setStore((st) => renameLayout(st, l.id, renaming.value))
                  setRenaming(null)
                }
              }}
            />
          ) : (
            <button
              key={l.id}
              type="button"
              className={`dock-preset${l.id === store.active ? ' on' : ''}`}
              aria-pressed={l.id === store.active}
              disabled={frozen}
              onClick={() => setStore((st) => selectLayout(st, l.id))}
              onContextMenu={(e) => {
                e.preventDefault()
                setLayoutMenu(l.id)
              }}
            >
              {l.name}
            </button>
          ),
        )}
        {naming === null ? (
          <button
            type="button"
            className="dock-preset dock-preset-add"
            disabled={frozen}
            aria-label="Save this arrangement as a new layout"
            title="Save this arrangement as a new layout"
            onClick={() => setNaming('')}
          >
            +
          </button>
        ) : (
          <input
            className="dock-name-input"
            autoFocus
            value={naming}
            placeholder="Layout name"
            aria-label="New layout name"
            onChange={(e) => setNaming(e.target.value)}
            onBlur={() => setNaming(null)}
            onKeyDown={(e) => {
              if (e.key === 'Escape') setNaming(null)
              if (e.key === 'Enter') {
                setStore((s) => saveAs(s, naming))
                setNaming(null)
              }
            }}
          />
        )}
        {current.builtin && (
          <button
            type="button"
            className="dock-preset dock-preset-aux"
            aria-label={`Reset ${current.name} to its preset`}
            disabled={frozen}
            title={`Reset ${current.name} to its preset`}
            onClick={() => setStore((st) => resetLayout(st, current.id))}
          >
            ↺
          </button>
        )}
        <div className="dock-menu" ref={layoutMenuRef}>
          <button
            type="button"
            className="dock-preset dock-preset-aux"
            aria-haspopup="menu"
            aria-expanded={layoutMenu !== null}
            aria-label={`Layout options for ${current.name}`}
            title={`Layout options for ${current.name}`}
            disabled={frozen}
            onClick={() => setLayoutMenu((m) => (m === null ? current.id : null))}
          >
            ⋮
          </button>
          {menuTarget !== null && (
            <div className="dock-menu-list dock-layout-menu" role="menu" aria-label={`Layout ${menuTarget.name}`}>
              <div className="dock-menu-heading">{menuTarget.name}</div>
              <button
                type="button"
                role="menuitem"
                disabled={frozen}
                onClick={() => {
                  setRenaming({ id: menuTarget.id, value: menuTarget.name })
                  setLayoutMenu(null)
                }}
              >
                Rename
              </button>
              <button
                type="button"
                role="menuitem"
                disabled={frozen || store.layouts.length <= 1}
                onClick={() => {
                  setStore((st) => deleteLayout(st, menuTarget.id))
                  setLayoutMenu(null)
                }}
              >
                Delete
              </button>
              <button
                type="button"
                role="menuitem"
                disabled={frozen || menuIndex <= 0}
                onClick={() => setStore((st) => moveLayout(st, menuTarget.id, -1))}
              >
                Move left
              </button>
              <button
                type="button"
                role="menuitem"
                disabled={frozen || menuIndex >= store.layouts.length - 1}
                onClick={() => setStore((st) => moveLayout(st, menuTarget.id, 1))}
              >
                Move right
              </button>
              <button
                type="button"
                role="menuitem"
                disabled={frozen || !canRestore}
                onClick={() => {
                  setStore((st) => restoreDefaultLayouts(st))
                  setLayoutMenu(null)
                }}
              >
                Restore default layouts
              </button>
            </div>
          )}
        </div>
      </div>
      <div className="dock-menu" ref={menuRef}>
        <button
          type="button"
          className="dock-preset"
          aria-haspopup="menu"
          aria-expanded={menuOpen}
          title={closed.length > 0 ? `${closed.length} closed` : 'Panels'}
          onClick={() => setMenuOpen((o) => !o)}
        >
          ⋯
        </button>
        {menuOpen && (
          <div className={`dock-menu-list${menuDrag ? ' dragging' : ''}`} role="menu">
            {closed.length === 0 && <div className="dock-menu-empty">Every panel is open</div>}
            {rows.map((p) => (
              // A div, not a <button>: Firefox does not start a drag from a button.
              <div
                key={p}
                role="menuitem"
                tabIndex={0}
                className="dock-menu-row"
                draggable
                title={`Open ${panelLabel(p, state)}, or drag it where you want it`}
                onDragStart={(e) => {
                  beginPanelDrag(e, p)
                  // Hide, never unmount: this row is the drag source.
                  setMenuDrag(true)
                }}
                onDragEnd={() => {
                  endPanelDrag()
                  setMenuDrag(false)
                  setMenuOpen(false)
                }}
                onClick={() => {
                  update((s) => revealPanel(s, p))
                  setMenuOpen(false)
                }}
                onKeyDown={(e) => {
                  if (e.key === 'Enter' || e.key === ' ') {
                    e.preventDefault()
                    update((s) => revealPanel(s, p))
                    setMenuOpen(false)
                  }
                }}
              >
                <span className="dock-grip" aria-hidden="true">
                  ⠿
                </span>
                {panelLabel(p, state)}
              </div>
            ))}
          </div>
        )}
      </div>
    </div>
  )
}
