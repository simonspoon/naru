import { useEffect } from 'react'
import type { DockState, PluginPanelInfo } from '../dockLayout'
import type { PluginPageRow } from '../panelsList'
import { PanelsPanel } from './PanelsPanel'

/**
 * The phone tier's left drawer (naru task 3173, docs/mobile.md): the Panels
 * list as an overlay with the same scrim and z-index the old sidebar had. Opened
 * by the tab bar's More (and Projects, with no project open). A row navigates
 * to the panel's page and closes the drawer; the scrim and Escape close it.
 * Rendered only while open, so the list costs nothing closed.
 */
export function PanelsDrawer({
  state,
  plugins,
  pages,
  unread,
  onClose,
  onNavigate,
}: {
  state: DockState
  plugins: readonly PluginPanelInfo[]
  pages: readonly PluginPageRow[]
  unread: number
  onClose: () => void
  /** After a row navigates: a folded main panel unfolds to show the page. */
  onNavigate: () => void
}) {
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.key === 'Escape' && !e.defaultPrevented) onClose()
    }
    window.addEventListener('keydown', onKey)
    return () => window.removeEventListener('keydown', onKey)
  }, [onClose])
  return (
    <>
      <div className="drawer-scrim" aria-hidden="true" onClick={onClose} />
      <nav className="panels-drawer" aria-label="Panels">
        <PanelsPanel
          state={state}
          plugins={plugins}
          pages={pages}
          unread={unread}
          focused={null}
          focusSeq={0}
          onReveal={() => {}}
          phone={{
            onNavigate: (hash) => {
              window.location.hash = hash
              onNavigate()
              onClose()
            },
          }}
        />
      </nav>
    </>
  )
}
