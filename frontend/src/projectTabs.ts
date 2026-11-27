// Project tabs (naru task 3073, docs/dock.md "Project tabs"): on the dock
// tiers every project route opens that project as its own dock tab,
// `project:<id>`, instead of replacing the Main panel's page. Pure: which
// project view a route names, and the tab's label.

/** The `ProjectTasksPage` props a project route names, minus its callbacks. */
export type ProjectPageRoute = {
  projectId: number
  taskId: number | null
  workflows: boolean
  workflowId: number | null
  git: boolean
  files: boolean
  artifacts: boolean
  terminal: boolean
  dashboard: boolean
  settings: boolean
  custom: boolean
  createTask: boolean
}

type View = 'git' | 'files' | 'artifacts' | 'terminal' | 'dashboard' | 'settings'

function route(projectId: string, over: Partial<ProjectPageRoute> = {}): ProjectPageRoute {
  return {
    projectId: Number(projectId),
    taskId: null,
    workflows: false,
    workflowId: null,
    git: false,
    files: false,
    artifacts: false,
    terminal: false,
    dashboard: false,
    settings: false,
    custom: false,
    createTask: false,
    ...over,
  }
}

/** The project view a hash path (query already split off) names, or null when
 *  it is not one of the project page's routes. */
export function projectPageRoute(path: string): ProjectPageRoute | null {
  let m = /^\/projects\/(\d+)\/workflows\/(\d+)$/.exec(path)
  if (m) return route(m[1], { workflows: true, workflowId: Number(m[2]) })
  m = /^\/projects\/(\d+)\/workflows$/.exec(path)
  if (m) return route(m[1], { workflows: true })
  m = /^\/projects\/(\d+)\/(git|files|artifacts|terminal|dashboard|settings)$/.exec(path)
  if (m) return route(m[1], { [m[2] as View]: true })
  m = /^\/projects\/(\d+)\/custom(?:\/tasks\/(\d+))?$/.exec(path)
  if (m) return route(m[1], { custom: true, taskId: m[2] ? Number(m[2]) : null })
  m = /^\/projects\/(\d+)\/create-task$/.exec(path)
  if (m) return route(m[1], { createTask: true })
  m = /^\/projects\/(\d+)(?:\/tasks\/(\d+))?$/.exec(path)
  if (m) return route(m[1], { taskId: m[2] ? Number(m[2]) : null })
  return null
}

/** A project tab shows at most this many characters of the name. */
export const PROJECT_TAB_MAX = 25

/** The tab's title: the name, cut to `PROJECT_TAB_MAX` characters with an
 *  ellipsis when longer (the full name is the tab's hover title). */
export function projectTabLabel(name: string): string {
  const chars = [...name]
  return chars.length > PROJECT_TAB_MAX ? `${chars.slice(0, PROJECT_TAB_MAX - 1).join('')}…` : name
}
