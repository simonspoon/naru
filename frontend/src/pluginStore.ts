// The one shared plugin list (naru task 3024, docs/plugins.md section 3): a
// single poller of `GET /api/plugins` behind a tiny external store, so the nav,
// the dock and every shell read the same list and none polls on its own.
//
// It polls only while something subscribes, every 2 s while a shown plugin is
// not `running` and every 20 s otherwise (`plugins.ts::pollInterval`). A failed
// or slow request keeps the last list and never blocks anything: before the
// first answer the list is `null`, which every reader treats as "no plugins
// known", never as "no such plugin".

import { useEffect, useSyncExternalStore } from 'react'
import { listPlugins } from './api'
import { POLL_FAST_MS, pollInterval } from './plugins'
import type { PluginStatus } from './types/PluginStatus'

export type PluginSnapshot = {
  /** `null` until the first answer. */
  list: PluginStatus[] | null
  /** `Date.now()` of the answer that produced `list` (the retry countdown's origin). */
  at: number
}

let snapshot: PluginSnapshot = { list: null, at: 0 }
let json = ''
const listeners = new Set<() => void>()
const shown = new Map<string, number>()
let timer: ReturnType<typeof setTimeout> | null = null
let inFlight = false
// A refresh asked for while a poll was running: one more poll right after it.
let pending = false
// Bumped by `setPlugin`: an answer from a poll that started before it is stale.
let edits = 0
// After a refresh the poll stays fast until this time: a call can find the
// plugin down a moment before the host reports it, so one ask may still say
// `running` (and the same right after a restart is asked for).
let fastUntil = 0
const FAST_AFTER_REFRESH_MS = 10000

function emit() {
  for (const fn of listeners) fn()
}

function accept(list: PluginStatus[]) {
  const next = JSON.stringify(list)
  if (next === json) return
  json = next
  snapshot = { list, at: Date.now() }
  emit()
}

function schedule() {
  if (timer !== null) clearTimeout(timer)
  timer = null
  if (listeners.size === 0) return
  const every = pollInterval(snapshot.list, [...shown.keys()])
  timer = setTimeout(() => void poll(), Date.now() < fastUntil ? Math.min(every, POLL_FAST_MS) : every)
}

async function poll(): Promise<void> {
  if (inFlight) return
  inFlight = true
  const started = edits
  try {
    // A hidden tab keeps its timer but asks nothing.
    if (!document.hidden || snapshot.list === null) {
      const list = await listPlugins()
      if (started === edits) accept(list)
      else pending = true
    }
  } catch {
    // Keep what was last known; the next tick tries again.
  } finally {
    inFlight = false
    if (pending) {
      pending = false
      void poll()
    } else {
      schedule()
    }
  }
}

/** Ask now (after a restart, an approve, or a call that found the plugin down). */
export function refreshPlugins(): void {
  fastUntil = Date.now() + FAST_AFTER_REFRESH_MS
  if (inFlight) pending = true
  else void poll()
}

/** Replace one plugin's record with a fresher one (an approve's answer), so the
 *  shell moves on without waiting for the next poll. */
export function setPlugin(p: PluginStatus): void {
  if (snapshot.list === null) return
  edits += 1
  accept(snapshot.list.map((x) => (x.id === p.id ? p : x)))
  schedule()
}

function subscribe(fn: () => void): () => void {
  listeners.add(fn)
  if (listeners.size === 1) void poll()
  return () => {
    listeners.delete(fn)
    if (listeners.size === 0 && timer !== null) {
      clearTimeout(timer)
      timer = null
    }
  }
}

/** The shared list. Subscribing starts the poller; the last unsubscribe stops it. */
export function usePlugins(): PluginSnapshot {
  return useSyncExternalStore(subscribe, () => snapshot)
}

/** Marks `id` as being shown by a shell while the caller is mounted, which
 *  speeds the poll up when that plugin is not running. */
export function useShownPlugin(id: string): void {
  useEffect(() => {
    shown.set(id, (shown.get(id) ?? 0) + 1)
    schedule()
    return () => {
      const n = (shown.get(id) ?? 1) - 1
      if (n <= 0) shown.delete(id)
      else shown.set(id, n)
      schedule()
    }
  }, [id])
}
