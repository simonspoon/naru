import type { GitStatus } from '../types/GitStatus'

/**
 * The active project's git summary beside the header's project switcher (naru
 * task 3173; it was the sidebar's per-project git line): branch, a dirty
 * marker with the changed-path count, ahead/behind arrows when an upstream is
 * set. Renders nothing when the project has no live repo. CSS hides it below
 * 1280px; the title carries the same text.
 */
export function HeaderGit({ git }: { git: GitStatus | undefined }) {
  if (!git) return null
  const parts = [git.branch]
  if (git.dirty > 0) parts.push(`±${git.dirty}`)
  if (git.ahead > 0) parts.push(`↑${git.ahead}`)
  if (git.behind > 0) parts.push(`↓${git.behind}`)
  return (
    <span className="header-git" title={parts.join(' ')}>
      <span className="header-git-branch">{git.branch}</span>
      {git.dirty > 0 && <span className="header-git-dirty">±{git.dirty}</span>}
      {git.ahead > 0 && <span>↑{git.ahead}</span>}
      {git.behind > 0 && <span>↓{git.behind}</span>}
    </span>
  )
}
