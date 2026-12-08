import { useState } from 'react'
import { newSplitId } from '../lib/paneTree'
import { PtySlot } from '../components/PtySlot'
import { rememberShell, scopeKey, shellIds } from '../lib/terminalShells'
import { LiveFocus } from './LiveFocus'

// Omitted project = the global `$HOME` shell endpoint, unchanged. A project
// scope passes its id straight through; the server resolves the cwd from
// that project's `local_path` (never a client-supplied path).
// `session=<shell id>` is what makes the shell persistent: the server keeps it
// under that id, so a reload or dropped socket reattaches to the same shell.
function scopeEndpoint(projectId: number | null, session: string): string {
  return projectId === null
    ? `/api/terminal/attach?session=${session}`
    : `/api/terminal/attach?project=${projectId}&session=${session}`
}

/**
 * One live shell filling the whole panel (naru task 3070) — a real
 * `portable-pty` process bridged over `/api/terminal/attach` (mesa task 394)
 * and rendered via a `PtySlot`/`PtyPool` (mesa task 399), never a
 * `PtyTerminal` mounted directly here. No page header and no pane header:
 * `exit` in the shell closes it, and the "shell closed" banner's
 * **reconnect** opens a fresh one.
 *
 * Mounted once, permanently, in `App.tsx` (mesa task 396) as a sibling of
 * `main`'s router outlet — never conditionally rendered — with visibility
 * toggled by the active `#/terminal` route. This is what lets the shell
 * process and websocket survive navigating away and back: this component is
 * never unmounted by navigation, only hidden.
 *
 * `projectId` (mesa task 524) switches this from the global page to a
 * project's own Terminal tab: same page, same pool — the only differences
 * are the endpoint (`?project=<id>`, so the server roots the shell in that
 * project's `local_path`) and which scope's shell id it restores from
 * `shellIds`. Ids are globally unique, so the flat pool namespace needs no
 * scope awareness.
 *
 * `instance` (naru task 3071) is a further Terminal dock panel's id
 * (`terminal:2`): a global shell of its own, scoped by that id.
 */
export function TerminalPage({
  projectId = null,
  active = true,
  instance = null,
}: { projectId?: number | null; active?: boolean; instance?: string | null } = {}) {
  const scope = scopeKey(projectId, instance)
  // Restore this scope's shell if it has one (the tab was open before), else
  // mint one. Callers render this with `key={scope}`, so a scope change is a
  // fresh mount and this initializer runs again for the new scope.
  const [id] = useState(() => {
    let existing = shellIds.get(scope)
    if (!existing) {
      existing = newSplitId()
      rememberShell(scope, existing)
    }
    return existing
  })
  const endpoint = scopeEndpoint(projectId, id)

  return (
    <div className={`terminal-page${projectId === null ? '' : ' terminal-page-embedded'}`}>
      {/* What the person is looking at (mesa task 888). Rendered rather than
          hooked, and only while this page is the visible one: the global
          Terminal is a **permanent sibling** in `App` (shells must survive
          navigation), so it is mounted the whole time the person is on some
          other page. A publisher that ran on mount would pin the context to
          `terminal` for the life of the app — and being the later sibling, it
          would win. Mounting the publisher with the visible page is what keeps
          "what are they looking at" answerable. The project tab renders this
          conditionally already, so it defaults to active.

          Which pane holds the keyboard is the browser's focus and nothing here
          tracks it, so the page is the whole report — a shell's contents are
          not mesa's to describe anyway. */}
      {active && (
        <LiveFocus ctx={{ kind: 'terminal', id: null, label: null, detail: null }} />
      )}
      <PtySlot id={id} endpoint={endpoint} closedMessage="shell closed" />
    </div>
  )
}
