import type { Workflow } from '../types/Workflow'
import { WorkflowsOverview } from '../pages/WorkflowsOverview'

/**
 * The Workflows dock panel (mesa task 1567, 1607): every workflow across all
 * projects (naru task 3074; it used to list only the routed project's). A row
 * opens its workflow in its own dock tab (`onOpen`, naru task 3091) and leaves
 * the route alone, so a graph can sit beside a page that is about something
 * else. The list is mounted only while the panel is `active` (shown), so a
 * hidden panel does not poll it.
 */
export function WorkflowsPanel({ active, onOpen }: { active: boolean; onOpen: (w: Workflow) => void }) {
  return <div className="dock-workflows">{active ? <WorkflowsOverview embedded onOpen={onOpen} /> : null}</div>
}
