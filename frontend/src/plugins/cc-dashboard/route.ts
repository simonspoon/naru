// The CC Dashboard plugin's own routes: the part of the app hash after
// `#/p/cc-dashboard/`, as the frame sees it (decoded). Pure — no DOM.
//
//   (empty)                      overview tab
//   skills-agents | projects | sessions   that tab
//   sessions/<id>[?project=N]            session detail
//   sessions/<id>/timeline[?project=N]   timeline (`/graph` is the older spelling)
//   projects/<n>                         the project-scoped dashboard (embed)
//
// `?project=N` is the origin (ccOrigin.ts) and rides in the route string
// itself, so it survives a reload and a copied URL. The app encodes the rest
// per path segment, so the `?` reaches the address as `%3F` and is handed back
// decoded; nothing here splits on a literal `?` in the hash.

import { ccOriginFromHash, splitHashQuery, type CcOrigin } from '../../ccOrigin'
import { CC_TABS, type CcTab } from '../../ccTab'
import { pluginHash } from '../../pluginRoute'

export const PLUGIN_ID = 'cc-dashboard'

export type CcRoute =
  | { page: 'tab'; tab: CcTab }
  | { page: 'project'; projectId: number }
  | { page: 'session'; sessionId: string; origin: CcOrigin }
  | { page: 'timeline'; sessionId: string; origin: CcOrigin }

const OVERVIEW: CcRoute = { page: 'tab', tab: 'overview' }

function decode(s: string): string {
  try {
    return decodeURIComponent(s)
  } catch {
    return s
  }
}

export function parseRoute(route: string): CcRoute {
  const { path, query } = splitHashQuery(route.replace(/^\/+/, ''))
  const origin = ccOriginFromHash(`?${query}`)
  const seg = path.split('/').filter((s) => s !== '')
  if (seg.length === 0) return OVERVIEW
  if (seg[0] === 'sessions') {
    if (seg.length === 1) return { page: 'tab', tab: 'sessions' }
    if (seg.length === 2) return { page: 'session', sessionId: decode(seg[1]), origin }
    if (seg.length === 3 && (seg[2] === 'timeline' || seg[2] === 'graph')) {
      return { page: 'timeline', sessionId: decode(seg[1]), origin }
    }
    return OVERVIEW
  }
  if (seg[0] === 'projects') {
    if (seg.length === 1) return { page: 'tab', tab: 'projects' }
    if (seg.length === 2 && /^[1-9][0-9]*$/.test(seg[1])) {
      return { page: 'project', projectId: Number(seg[1]) }
    }
    return OVERVIEW
  }
  const tab = CC_TABS.find((t) => t === seg[0])
  return seg.length === 1 && tab !== undefined && tab !== 'overview'
    ? { page: 'tab', tab }
    : OVERVIEW
}

const suffix = (origin: CcOrigin) => (origin === null ? '' : `?project=${origin}`)

export const tabRoute = (tab: CcTab): string => (tab === 'overview' ? '' : tab)
// The id is encoded here (an id with `?`, `#` or `/` would split the route) and
// decoded again by `parseRoute`.
export const sessionRoute = (id: string, origin: CcOrigin): string =>
  `sessions/${encodeURIComponent(id)}${suffix(origin)}`
export const timelineRoute = (id: string, origin: CcOrigin): string =>
  `sessions/${encodeURIComponent(id)}/timeline${suffix(origin)}`
export const projectRoute = (projectId: number): string => `projects/${projectId}`

/** The app address of one of this plugin's routes, for `naru.navigate`. */
export const appHash = (route: string): string => pluginHash(PLUGIN_ID, route)

/** The app's own project Dashboard tab. */
export const projectDashboardHash = (projectId: number): string =>
  `#/projects/${projectId}/dashboard`

/** Where a back link goes: a route inside this plugin, or an app address. */
export type NavTarget = { route: string } | { app: string }

/** The detail/timeline back link target for an origin (ccBackLink's twin). */
export function backTarget(origin: CcOrigin): NavTarget {
  return origin === null ? { route: 'sessions' } : { app: projectDashboardHash(origin) }
}
