import type { Project } from './types/Project'

// Manual project attribution of a cc session or one subagent run (naru task
// 2890, `docs/cc-dashboard.md` "Manual project assignment"). The pure half of
// the `<select>` on the session detail page.

/** The `<select>` value meaning "no override: attribute by cwd". */
export const AUTO = ''

/** The select value for an assignment (`null` = none). */
export function assignmentValue(projectId: number | null): string {
  return projectId == null ? AUTO : String(projectId)
}

/** The `project_id` a select value stands for (`null` = remove). */
export function parseAssignmentValue(value: string): number | null {
  const id = Number(value)
  return value === AUTO || !Number.isInteger(id) ? null : id
}

/**
 * The projects worth offering: only a project with a `local_path` can receive
 * telemetry (the server ignores an assignment to one without), but the project
 * a row is *already* assigned to stays listed so the select never lies.
 * Archived projects are left out unless they are that one.
 */
export function assignableProjects(projects: Project[], current: number | null): Project[] {
  return projects
    .filter((p) => p.id === current || (p.local_path != null && !p.archived))
    .sort((a, b) => a.name.localeCompare(b.name))
}
