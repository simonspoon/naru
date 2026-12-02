import { useEffect, useMemo, useRef, useState } from 'react'
import type { DockState, PanelId, PluginPanelInfo } from '../dockLayout'
import { shouldIgnoreShortcut } from '../keyboardScope'
import { pluginHref } from '../lastView'
import { filterPanels, panelsList, phoneRoute, phoneRows, type PanelRow, type PluginPageRow } from '../panelsList'

/**
 * Every dock panel in one list (naru task 3172, docs/dock.md "Panels panel"):
 * grouped, filterable, a green dot on the ones showing, the focused one marked
 * with an edge. A click only ever reveals (opens a closed panel, brings an open
 * one forward) and never closes. Mounted by App only while visible. The list
 * model, and every rule about what is in it, is `panelsList.ts`.
 *
 * On the phone tier (naru task 3173) it is the left drawer's body: there is no
 * dock to reveal into, so `phone` swaps the reveal for navigating to the
 * panel's page, and rows with no page there are left out.
 */
export function PanelsPanel({
  state,
  plugins,
  pages = [],
  unread,
  focused,
  focusSeq,
  onReveal,
  phone,
}: {
  state: DockState
  plugins: readonly PluginPanelInfo[]
  /** Plugin pages with no dock panel: each row follows its address. */
  pages?: readonly PluginPageRow[]
  unread: number
  /** The panel in the dock group that last took focus, or null. */
  focused: PanelId | null
  /** Bumps to focus the filter (the shortcut, a reveal of this panel). */
  focusSeq: number
  onReveal: (id: PanelId) => void
  /** The phone tier's drawer: rows navigate instead of revealing. */
  phone?: { onNavigate: (hash: string) => void }
}) {
  const [query, setQuery] = useState('')
  const input = useRef<HTMLInputElement>(null)
  const root = useRef<HTMLDivElement>(null)
  const groups = useMemo(() => {
    const all = panelsList(state, plugins, unread, pages)
    return filterPanels(phone ? phoneRows(all, pluginHref) : all, query)
  }, [state, plugins, pages, unread, query, phone])
  const open = (r: PanelRow) => {
    const to = phone ? phoneRoute(r, pluginHref) : (r.href ?? null)
    if (phone && to !== null) phone.onNavigate(to)
    else if (to !== null) window.location.hash = to
    else onReveal(r.id)
  }

  // Only a bump focuses: a mount (a saved layout, a tab click) leaves focus be.
  useEffect(() => {
    if (focusSeq > 0) input.current?.focus()
  }, [focusSeq])

  // `/` focuses the filter while this panel is on screen. A bare key, so it
  // stands down in any other field, a terminal or a modal (keyboardScope.ts).
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.key !== '/' || e.defaultPrevented || shouldIgnoreShortcut(e)) return
      e.preventDefault()
      input.current?.focus()
    }
    window.addEventListener('keydown', onKey)
    return () => window.removeEventListener('keydown', onKey)
  }, [])

  const first = groups[0]?.rows[0]
  return (
    <div className="panels-panel" ref={root}>
      <div className="panels-filter">
        <input
          ref={input}
          type="text"
          value={query}
          placeholder="Filter panels"
          aria-label="Filter panels"
          spellCheck={false}
          autoComplete="off"
          onChange={(e) => setQuery(e.target.value)}
          onKeyDown={(e) => {
            if (e.key === 'Escape' && query !== '') {
              e.preventDefault()
              setQuery('')
            } else if (e.key === 'Enter' && first) {
              e.preventDefault()
              open(first)
            }
          }}
        />
        <kbd className="panels-hint" aria-hidden="true">
          /
        </kbd>
      </div>
      <div className="panels-scroll">
        {groups.length === 0 ? (
          <p className="panels-empty muted">No panels match “{query.trim()}”</p>
        ) : (
          groups.map((g) => (
            <section key={g.name} className="panels-group" aria-label={g.name}>
              <h3 className="panels-heading">{g.name}</h3>
              {g.rows.map((r) => (
                <button
                  key={r.id}
                  type="button"
                  className={`panels-row${r.id === focused ? ' focused' : ''}`}
                  aria-current={r.id === focused ? 'true' : undefined}
                  onClick={() => open(r)}
                >
                  <span className="panels-glyph" aria-hidden="true">
                    {r.glyph}
                  </span>
                  <span className="panels-label">{r.label}</span>
                  {r.count !== undefined && <span className="panels-badge">{r.count}</span>}
                  {!phone && (
                    <span
                      className={`panels-dot${r.open ? ' open' : ''}`}
                      role="img"
                      aria-label={r.open ? 'open' : 'closed'}
                    />
                  )}
                </button>
              ))}
            </section>
          ))
        )}
      </div>
    </div>
  )
}
