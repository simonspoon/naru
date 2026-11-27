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
export const shellIds = new Map<string, string>()

export function scopeKey(projectId: number | null, instance: string | null): string {
  if (instance !== null) return `instance:${instance}`
  return projectId === null ? 'global' : `project:${projectId}`
}

/** A further Terminal panel instance closed (naru task 3071): its shell goes
 *  with it, and a later instance of the same number starts a fresh one. */
export function closeTerminalInstance(instance: string): void {
  const scope = scopeKey(null, instance)
  const id = shellIds.get(scope)
  if (id === undefined) return
  shellIds.delete(scope)
  ptyPool.remove(id)
}
