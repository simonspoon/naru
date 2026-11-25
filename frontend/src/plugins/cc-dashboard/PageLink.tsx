import type { ReactNode } from 'react'
import { goTarget } from './nav'
import { appHash, type NavTarget } from './route'

// A link that navigates through the SDK instead of the frame's own address
// (an anchor to a hash inside a sandboxed frame would navigate the frame
// itself). `href` is the app address the target names, kept for the status
// bar; a plain click is taken over.
export function PageLink({
  to,
  className,
  children,
}: {
  to: NavTarget
  className?: string
  children: ReactNode
}) {
  return (
    <a
      className={className}
      href={'route' in to ? appHash(to.route) : to.app}
      onClick={(e) => {
        e.preventDefault()
        goTarget(to)
      }}
    >
      {children}
    </a>
  )
}
