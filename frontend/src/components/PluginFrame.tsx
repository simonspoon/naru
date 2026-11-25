import { useEffect, useMemo, useRef, useState, type RefObject } from 'react'
import { ApiError, pluginRpc } from '../api'
import { boardThemeVars } from '../boardTheme'
import { useLiveContext } from '../liveContext'
import { newPanelKey } from '../panelSdk'
import { pluginHash, pluginFrameSrc } from '../pluginRoute'
import {
  classifyRequest,
  errorReply,
  eventMessage,
  type FrameEvent,
  okReply,
  parseFrameMessage,
  type Reply,
  type Surface,
} from '../plugins'
import { refreshPlugins } from '../pluginStore'
import { cssVar, onThemeChange } from '../theme'

// A plugin's page or panel (naru task 3024, docs/plugins.md section 5): the
// sandboxed iframe and the bridge `window.naru` (core/plugins/sdk.js) talks to.
// Everything the page decides is in `plugins.ts`; this owns the DOM half: the
// per-mount key, the `e.source` check, and the three things pushed to the
// frame (route, theme, the hello answer).

function postTo(frame: RefObject<HTMLIFrameElement | null>, msg: Reply | FrameEvent) {
  // A sandboxed frame has an opaque origin, which cannot be targeted. Read
  // at send time: the dock reparenting the frame replaces its window.
  frame.current?.contentWindow?.postMessage(msg, '*')
}

function readTheme(): Record<string, string> {
  return boardThemeVars((name) => cssVar(name, ''))
}

export function PluginFrame({
  id,
  path,
  surface,
  route,
  title,
}: {
  id: string
  /** The file under the plugin's `ui.dir` this surface loads. */
  path: string
  surface: Surface
  /** The decoded part of the hash after `#/p/<id>/`; page and embed only. */
  route?: string
  title?: string
}) {
  const frameRef = useRef<HTMLIFrameElement>(null)
  // Per-mount key the frame sends with every request (see parseFrameMessage).
  const [key] = useState(newPanelKey)
  const src = useMemo(() => pluginFrameSrc(id, path, key), [id, path, key])
  // What the frame last knew: its route, and whether it has said hello.
  const knownRoute = useRef(route ?? '')
  const ready = useRef(false)
  const theme = useRef(readTheme())
  const [context, setContext] = useState<{ label: string | null; detail: string | null } | null>(null)

  useLiveContext(context === null ? null : { kind: 'plugin', id, label: context.label, detail: context.detail })

  useEffect(() => {
    const onMessage = (e: MessageEvent) => {
      const win = frameRef.current?.contentWindow
      if (!win || e.source !== win) return
      const req = parseFrameMessage(e.data, key)
      if (req === null) return
      const act = classifyRequest(req)
      switch (act.do) {
        case 'error':
          postTo(frameRef, errorReply(req.id, act.code, act.message))
          return
        case 'hello':
          ready.current = true
          postTo(frameRef, okReply(req.id, { surface, route: knownRoute.current, theme: theme.current }))
          return
        case 'setRoute': {
          const rest = act.route.replace(/^\/+/, '')
          knownRoute.current = rest
          // The page's own address follows; no hashchange event reaches the
          // frame because the route it holds is already this one.
          if (surface === 'page') window.location.replace(pluginHash(id, rest))
          postTo(frameRef, okReply(req.id, null))
          return
        }
        case 'navigate':
          window.location.hash = act.hash
          postTo(frameRef, okReply(req.id, null))
          return
        case 'setContext':
          setContext({ label: act.label, detail: act.detail })
          postTo(frameRef, okReply(req.id, null))
          return
        case 'rpc':
          // The plugin is the one this component was built for, never one the
          // message names.
          pluginRpc(id, req.method, req.params, surface).then(
            (r) => postTo(frameRef, okReply(req.id, r.result)),
            (err: unknown) => {
              const code = err instanceof ApiError ? err.code : 'error'
              postTo(frameRef, errorReply(req.id, code, err instanceof Error ? err.message : 'request failed'))
              // The plugin is down: the shell unmounts this frame on the next poll.
              if (code === 'unavailable') refreshPlugins()
            },
          )
      }
    }
    window.addEventListener('message', onMessage)
    return () => window.removeEventListener('message', onMessage)
  }, [id, surface, key])

  // A hash change reaches the frame as an event, never a reload. The frame's
  // own `setRoute` already recorded its route, so that echo sends nothing.
  useEffect(() => {
    if (route === undefined || route === knownRoute.current) return
    knownRoute.current = route
    if (ready.current) postTo(frameRef, eventMessage('route', { route }))
  }, [route])

  useEffect(
    () =>
      onThemeChange(() => {
        const next = readTheme()
        if (JSON.stringify(next) === JSON.stringify(theme.current)) return
        theme.current = next
        if (ready.current) postTo(frameRef, eventMessage('theme', { vars: next }))
      }),
    [],
  )

  return <iframe ref={frameRef} className="plugin-frame" title={title ?? id} sandbox="allow-scripts" src={src} />
}
