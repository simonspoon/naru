import { useSyncExternalStore } from 'react'
import { appHash, type NavTarget } from './route'
import { naru } from './sdk'

// The frame's current route, as a tiny external store: `naru.setRoute` tells
// the page but fires no event back, so the views read it from here. Set once
// from `naru.route` and on every `onRoute` event (back button, a link).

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

/** Go to one of this plugin's routes. On the page surface that is the
 *  frame's own address; from the embed (the project Dashboard tab) the whole
 *  app goes to the plugin's page. */
export function go(route: string): void {
  if (naru().surface === 'page') {
    setCurrentRoute(route)
    quiet(naru().setRoute(route))
  } else {
    quiet(naru().navigate(appHash(route)))
  }
}

/** Go to an app address (`#/projects/3/dashboard`). */
export function goApp(hash: string): void {
  quiet(naru().navigate(hash))
}

export function goTarget(t: NavTarget): void {
  if ('route' in t) go(t.route)
  else goApp(t.app)
}
