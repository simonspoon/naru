// Pure logic for the knowledge base page (naru task 1928, reworked in 1942):
// the `#/kb/<path>` address of one note and the route that names it. No
// React, so it is unit-tested (kbFilter.test.ts).

/** Whether a hash path is a knowledge base address: `/kb` or `/kb/<path>`. */
export function isKbPath(path: string): boolean {
  return /^\/kb(?:\/.+)?$/.test(path)
}

/** The note path a `#/kb/<path>` route names, or null for `#/kb` / non-kb. */
export function kbPathFromRoute(path: string): string | null {
  const m = /^\/kb\/(.+)$/.exec(path)
  if (!m) return null
  try {
    return decodeURIComponent(m[1])
  } catch {
    return null
  }
}

/** The hash address of a note (the inverse of `kbPathFromRoute`). */
export function kbNoteHref(path: string): string {
  return `#/kb/${path.split('/').map(encodeURIComponent).join('/')}`
}

/** Where a link's href leads inside the knowledge base, or null when it leaves
 *  it: the dock panel (naru task 3037) opens `{ note }` in place, the front
 *  page for `note: null`, and lets every other link navigate the app. */
export function kbLinkTarget(href: string | null | undefined): { note: string | null } | null {
  if (!href?.startsWith('#') || !isKbPath(href.slice(1))) return null
  return { note: kbPathFromRoute(href.slice(1)) }
}
