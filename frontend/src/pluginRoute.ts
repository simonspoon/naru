// Plugin addresses (naru task 3024, docs/plugins.md section 5): the page at
// `#/p/<id>[/<rest>]` and the URL of the frame that shows it. Pure, so the
// router's one new match and the frame's `src` are testable without a DOM.

/** The one route match, the doc's regex. `<id>` is a manifest id, `<rest>` is
 *  whatever the plugin keeps after it (its own deep link). */
export const PLUGIN_ROUTE = /^\/p\/([a-z][a-z0-9-]+)(?:\/(.*))?$/

/** A plugin id as a manifest may spell it: the route's `<id>` pattern. */
export const PLUGIN_ID = /^[a-z][a-z0-9-]+$/

/** `{id, rest}` for a hash path (`/p/cc/sessions/3`), `rest` empty when absent;
 *  null for any other route. */
export function parsePluginRoute(path: string): { id: string; rest: string } | null {
  const m = PLUGIN_ROUTE.exec(path)
  return m === null ? null : { id: m[1], rest: m[2] ?? '' }
}

/** A route as the frame sees it, as it sits in the hash: leading slashes
 *  dropped (so `/x` and `x` are one address) and each segment percent-encoded. */
export function encodeRoute(route: string): string {
  return route.replace(/^\/+/, '').split('/').map(encodeURIComponent).join('/')
}

/** The inverse, for what the router read out of the hash. A segment that is
 *  not valid percent-encoding is kept as written. */
export function decodeRoute(raw: string): string {
  return raw
    .split('/')
    .map((seg) => {
      try {
        return decodeURIComponent(seg)
      } catch {
        return seg
      }
    })
    .join('/')
}

/** The hash address of a plugin's page; `rest` is the decoded route. */
export function pluginHash(id: string, rest = ''): string {
  const r = encodeRoute(rest)
  return r === '' ? `#/p/${id}` : `#/p/${id}/${r}`
}

/** The frame's `src`: a file under the plugin's `ui.dir`, the per-mount key in
 *  the fragment (never sent to the server). The manifest path is encoded one
 *  segment at a time. */
export function pluginFrameSrc(id: string, path: string, key: string): string {
  const file = path
    .split('/')
    .filter((s) => s !== '')
    .map(encodeURIComponent)
    .join('/')
  return `/plugins/${id}/ui/${file}#k=${key}`
}
