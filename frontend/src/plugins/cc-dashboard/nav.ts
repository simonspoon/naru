import { useSyncExternalStore } from 'react'
import { appHash, type NavTarget } from './route'
import { naru } from './sdk'

// The frame's current route, as a tiny external store the views read from.
// Set once from `naru.route`, on every `onRoute` event (back button, a link)
// and at once by `go`.

let current = ''
const listeners = new Set<() => void>()

export function setCurrentRoute(route: string): void {
  const next = route.replace(/^\/+/, '')
  if (next === current) return
  current = next
  for (const fn of listeners) fn()
}

function subscribe(fn: () => void): () => void {
  listeners.add(fn)
  return () => {
    listeners.delete(fn)
  }
}

export function useRoute(): string {
  return useSyncExternalStore(subscribe, () => current)
}

const quiet = (p: Promise<void>) => void p.catch(() => {})

/** Go to one of this plugin's routes. A navigation sets the app's hash, so it
 *  is a history entry and Back returns to the previous view (`setRoute` would
 *  replace it); on the page the app hands the route back as an `onRoute`
 *  event without remounting the frame, from the embed (the project Dashboard
 *  tab) the whole app goes to the plugin's page. The dock panel (naru task
 *  3033) keeps its own route: a move inside it changes only the panel, never
 *  the app's address. */
export function go(route: string): void {
  const surface = naru().surface
  if (surface === 'page' || surface === 'panel') setCurrentRoute(route)
  if (surface !== 'panel') quiet(naru().navigate(appHash(route)))
}

/** Go to an app address (`#/projects/3/dashboard`). */
export function goApp(hash: string): void {
  quiet(naru().navigate(hash))
}

export function goTarget(t: NavTarget): void {
  if ('route' in t) go(t.route)
  else goApp(t.app)
}
