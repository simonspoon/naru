import { closeTerminalSession } from '../api'
import * as ptyPool from './ptyPool'

// Per-scope shell ids, surviving `TerminalPage`'s own unmount (mesa task
// 524). The global page (`scope === 'global'`) is mounted permanently in
// `App.tsx` and never needs this, but the project Terminal tab renders
// inside `<main>`'s routed content, so navigating to another tab unmounts
// it. The shell survives that already — its `PtyTerminal` lives in the
// always-mounted `PtyPool`, keyed by this id, and a `PtySlot` merely
// relocates its container (see `ptyPool.ts`) — but the id itself is plain
// component state, which would be minted fresh on the way back and orphan
// the still-running shell. Keeping it here, keyed by scope, is what makes
// "navigate away and back" on a project tab behave like the global page's
// visibility toggle.
//
// Kept in `sessionStorage` too (naru task 3276): the server holds the shell
// under this id (`?session=<id>`), so a reload that mints fresh ids would
// orphan every running shell. sessionStorage is per browser tab, so each tab
// keeps its own shells exactly as before, and a reload restores them.
const STORAGE_KEY = 'naru.terminalShells'
const SHELL_ID = /^[A-Za-z0-9_-]{1,64}$/

/** Reads a persisted scope -> shell-id map; anything malformed is dropped. */
export function parseShellIds(raw: string | null): Map<string, string> {
  const out = new Map<string, string>()
  if (raw === null) return out
  let parsed: unknown
  try {
    parsed = JSON.parse(raw)
  } catch {
    return out
  }
  if (typeof parsed !== 'object' || parsed === null || Array.isArray(parsed)) return out
  for (const [scope, id] of Object.entries(parsed)) {
    if (typeof id === 'string' && SHELL_ID.test(id)) out.set(scope, id)
  }
  return out
}

export function serializeShellIds(ids: ReadonlyMap<string, string>): string {
  return JSON.stringify(Object.fromEntries(ids))
}

function storage(): Storage | null {
  try {
    return typeof sessionStorage === 'undefined' ? null : sessionStorage
  } catch {
    return null // storage blocked: shells just don't survive a reload
  }
}

export const shellIds = parseShellIds(storage()?.getItem(STORAGE_KEY) ?? null)

function persist(): void {
  try {
    storage()?.setItem(STORAGE_KEY, serializeShellIds(shellIds))
  } catch {
    // quota or blocked: in-memory map still works for this page load
  }
}

/** Records `scope`'s shell id, surviving a reload of this tab. */
export function rememberShell(scope: string, id: string): void {
  shellIds.set(scope, id)
  persist()
}

export function scopeKey(projectId: number | null, instance: string | null): string {
  if (instance !== null) return `instance:${instance}`
  return projectId === null ? 'global' : `project:${projectId}`
}

/** A further Terminal panel instance closed (naru task 3071): its shell goes
 *  with it, and a later instance of the same number starts a fresh one. The
 *  server keeps the process past the socket (naru task 3276), so closing the
 *  panel also ends it there — fire-and-forget; an unreachable server just
 *  leaves it to the idle timeout. */
export function closeTerminalInstance(instance: string): void {
  const scope = scopeKey(null, instance)
  const id = shellIds.get(scope)
  if (id === undefined) return
  shellIds.delete(scope)
  persist()
  ptyPool.remove(id)
  void closeTerminalSession(id).catch(() => {})
}
