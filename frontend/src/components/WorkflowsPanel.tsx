import { useState } from 'react'
import { WorkflowBuilderView } from '../pages/WorkflowBuilderView'
import { WorkflowsOverview } from '../pages/WorkflowsOverview'

/**
 * The Workflows dock panel (mesa task 1567, 1607): every workflow across all
 * projects (naru task 3074; it used to list only the routed project's), opened
 * in place, so a graph can sit beside a page that is about something else. A
 * row link would navigate the *main* panel to the builder's route; here it
 * opens the builder in this panel instead and leaves the route alone. The list
 * is mounted only while the panel is `active` (shown), so a hidden panel does
 * not poll it; an open builder stays mounted.
 */
export function WorkflowsPanel({ active }: { active: boolean }) {
  // The workflow open here and the project it belongs to (null for a global one).
  const [open, setOpen] = useState<{ projectId: number | null; id: number } | null>(null)
  return (
    <div
      className="dock-workflows"
      onClickCapture={(e) => {
        const a = (e.target as HTMLElement).closest('a')
        const href = a?.getAttribute('href') ?? ''
        if (e.metaKey || e.ctrlKey || e.shiftKey) return
        // The builder's own "← workflows" link goes back to the list here.
        if (/^#\/(projects\/\d+\/)?workflows$/.test(href)) {
          e.preventDefault()
          setOpen(null)
          return
        }
        const m = /^#\/(?:projects\/(\d+)\/)?workflows\/(\d+)$/.exec(href)
        if (!m) return
        e.preventDefault()
        setOpen({ projectId: m[1] === undefined ? null : Number(m[1]), id: Number(m[2]) })
      }}
    >
      {open !== null ? (
        <WorkflowBuilderView
          key={open.id}
          projectId={open.projectId}
          workflowId={open.id}
          onDeleted={() => setOpen(null)}
        />
      ) : active ? (
        <WorkflowsOverview embedded />
      ) : null}
    </div>
  )
}
