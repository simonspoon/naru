import { useEffect, useMemo } from 'react'
import { applyPluginPanelsToStore } from '../dockLayout'
import { dockPanelEntries } from '../plugins'
import { usePlugins } from '../pluginStore'
import type { useDockStore } from '../useDockStore'

/**
 * Keeps the saved layouts in line with the installed plugins (naru task 3024):
 * a `plugin:<id>` tab whose plugin is absent from the list is dropped (an invalid
 * plugin is still listed, so it keeps its tab) and each panel's title is
 * written into the layout. Renders nothing, and does nothing before the first
 * `GET /api/plugins` answer: on load the list has not arrived, and a saved tab
 * must not be dropped for want of it.
 */
export function PluginDockSync({ setStore }: { setStore: ReturnType<typeof useDockStore>['setStore'] }) {
  const { list } = usePlugins()
  const synced = useMemo(
    () => (list === null ? null : { entries: dockPanelEntries(list), present: list.map((p) => `plugin:${p.id}`) }),
    [list],
  )
  useEffect(() => {
    if (synced !== null) setStore((s) => applyPluginPanelsToStore(s, synced.entries, synced.present))
  }, [synced, setStore])
  return null
}
