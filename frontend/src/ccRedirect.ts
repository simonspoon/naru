// The CC Dashboard left the core app for the `cc-dashboard` plugin (naru task
// 3025, docs/plugins.md section 8). Two pure decisions live here, so they are
// testable without a DOM: where each retired `#/cc…` address goes, and where
// the landing page (`#/`) goes.

import { ccOriginFromHash, splitHashQuery } from './ccOrigin'
import { pluginHash } from './pluginRoute'
import type { PluginStatus } from './types/PluginStatus'

export const CC_PLUGIN_ID = 'cc-dashboard'

const TABS = ['skills-agents', 'projects', 'sessions']

/** The plugin address a retired `#/cc…` hash path (no leading `#`, query
 *  included) now lives at, or null when `hash` is not one. The `?project=N`
 *  origin rides into the plugin's route; `/graph` is the timeline's old name. */
export function ccRedirectHash(hash: string): string | null {
  const { path } = splitHashQuery(hash)
  const seg = path.split('/').filter((s) => s !== '')
  if (seg[0] !== 'cc') return null
  const origin = ccOriginFromHash(hash)
  const q = origin === null ? '' : `?project=${origin}`
  const tab = seg[1]
  if (seg.length === 1) return pluginHash(CC_PLUGIN_ID)
  if (tab === 'sessions' && seg.length === 3) {
    return pluginHash(CC_PLUGIN_ID, `sessions/${encodeURIComponent(decode(seg[2]))}${q}`)
  }
  if (tab === 'sessions' && seg.length === 4 && (seg[3] === 'timeline' || seg[3] === 'graph')) {
    return pluginHash(CC_PLUGIN_ID, `sessions/${encodeURIComponent(decode(seg[2]))}/timeline${q}`)
  }
  if (seg.length === 2 && TABS.includes(tab)) return pluginHash(CC_PLUGIN_ID, tab)
  // Anything else under /cc was the overview before (the old matcher ignored it
  // only by not matching; the overview is the closest address).
  return pluginHash(CC_PLUGIN_ID)
}

function decode(s: string): string {
  try {
    return decodeURIComponent(s)
  } catch {
    return s
  }
}

/** Where `#/` goes: `null` while the plugin list is unknown, the plugin's page
 *  when `cc-dashboard` is `running` or `starting`, the projects panel otherwise. */
export function landingHash(list: readonly PluginStatus[] | null): string | null {
  if (list === null) return null
  const p = list.find((x) => x.id === CC_PLUGIN_ID)
  return p !== undefined && (p.status === 'running' || p.status === 'starting')
    ? pluginHash(CC_PLUGIN_ID)
    : '#/projects'
}
