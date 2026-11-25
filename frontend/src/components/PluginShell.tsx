import { useEffect, useState } from 'react'
import { approvePlugin, getPluginLog, restartPlugin } from '../api'
import { rememberPluginView } from '../lastView'
import { decodeRoute } from '../pluginRoute'
import {
  approvalPrompt,
  reasonLine,
  retrySeconds,
  shellKind,
  surfacePath,
  type Surface,
} from '../plugins'
import { refreshPlugins, setPlugin, usePlugins, useShownPlugin } from '../pluginStore'
import type { PluginStatus } from '../types/PluginStatus'
import { PluginFrame } from './PluginFrame'

// The status shell around a plugin's page or panel (naru task 3024,
// docs/plugins.md section 3, "What the UI shows when a plugin is down"). It
// reads the one shared plugin list, mounts the frame only while `running`, and
// renders every other state itself. Plugin names and errors come from a
// manifest and are untrusted: they appear as text nodes only.

function Restarting({ p, at }: { p: PluginStatus; at: number }) {
  // The poll reports the delay once; the countdown ticks locally.
  const [now, setNow] = useState(() => Date.now())
  useEffect(() => {
    const t = setInterval(() => setNow(Date.now()), 1000)
    return () => clearInterval(t)
  }, [])
  return (
    <div className="plugin-shell-note plugin-shell-restarting" role="status">
      <p>{p.name} is restarting…</p>
      {p.status === 'backoff' && p.retry_in_ms !== null && (
        <p className="muted plugin-shell-retry">Retrying in {retrySeconds(p.retry_in_ms, now - at)} s</p>
      )}
    </div>
  )
}

function Failed({ p }: { p: PluginStatus }) {
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState<string | null>(null)
  const [log, setLog] = useState<string | null>(null)

  async function restart() {
    setBusy(true)
    setError(null)
    try {
      await restartPlugin(p.id)
      refreshPlugins()
    } catch (e) {
      setError(e instanceof Error ? e.message : String(e))
    } finally {
      setBusy(false)
    }
  }

  async function viewLog() {
    if (log !== null) {
      setLog(null)
      return
    }
    setError(null)
    try {
      setLog((await getPluginLog(p.id)).log)
    } catch (e) {
      setError(e instanceof Error ? e.message : String(e))
    }
  }

  return (
    <div className="plugin-shell-note plugin-shell-failed" role="alert">
      <p>{p.name} stopped after repeated crashes</p>
      {p.last_error !== null && <p className="muted plugin-shell-error">{p.last_error}</p>}
      <div className="plugin-shell-actions">
        <button type="button" disabled={busy} onClick={() => void restart()}>
          Restart
        </button>
        <button type="button" onClick={() => void viewLog()}>
          {log === null ? 'View log' : 'Hide log'}
        </button>
      </div>
      {error !== null && <p className="error">{error}</p>}
      {log !== null && <pre className="plugin-shell-log">{log === '' ? '(the log is empty)' : log}</pre>}
    </div>
  )
}

function Approval({ p }: { p: PluginStatus }) {
  const prompt = approvalPrompt(p)
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState<string | null>(null)

  async function allow() {
    setBusy(true)
    setError(null)
    try {
      setPlugin(await approvePlugin(p.id))
      refreshPlugins()
    } catch (e) {
      setError(e instanceof Error ? e.message : String(e))
    } finally {
      setBusy(false)
    }
  }

  return (
    <div className="plugin-shell-note plugin-approval">
      <h2>{prompt.name}</h2>
      <p className="muted plugin-approval-meta">
        {prompt.id} {prompt.version}
      </p>
      <p className="muted plugin-approval-entry">
        Runs: <code>{prompt.entry}</code>
      </p>
      <p className="plugin-approval-intro">{prompt.intro}</p>
      <ul className="plugin-approval-list">
        {prompt.lines.map((l) => (
          <li key={l.permission} className={l.highImpact ? 'plugin-perm high-impact' : 'plugin-perm'}>
            {l.text}
            {l.highImpact && <span className="plugin-perm-flag"> (high impact)</span>}
          </li>
        ))}
        {prompt.lines.length === 0 && <li className="muted">Nothing beyond its own page.</li>}
      </ul>
      <div className="plugin-shell-actions">
        <button type="button" disabled={busy} onClick={() => void allow()}>
          Allow
        </button>
      </div>
      {error !== null && <p className="error">{error}</p>}
    </div>
  )
}

/**
 * `id`'s page or panel: the frame while `running`, the state's own body
 * otherwise. `route` is the page's `<rest>` (handed to the frame as
 * `naru.route`).
 */
export function PluginShell({ id, surface, route }: { id: string; surface: Surface; route?: string }) {
  const { list, at } = usePlugins()
  useShownPlugin(id)
  const kind = shellKind(list, id, surface)
  const p = list?.find((x) => x.id === id)
  const running = kind === 'frame'
  // A page is a last view only while its plugin runs.
  useEffect(() => {
    if (running && surface === 'page' && route !== undefined) rememberPluginView(id, route)
  }, [running, surface, id, route])

  let body
  if (kind === 'loading') {
    body = <p className="muted dock-empty-note">Loading…</p>
  } else if (kind === 'not-found' || p === undefined) {
    // The app's normal not-found page is its placeholder; a panel has no page to fall back to.
    body =
      surface === 'panel' ? (
        <p className="muted dock-empty-note">This plugin is not installed.</p>
      ) : (
        <p className="muted placeholder">Select a project.</p>
      )
  } else if (kind === 'frame') {
    body = (
      <PluginFrame
        // A new process (a restart the poll missed) gets a fresh frame.
        key={p.pid ?? 0}
        id={id}
        path={surfacePath(p, surface)!}
        surface={surface}
        route={route}
        title={p.name}
      />
    )
  } else if (kind === 'restarting') {
    body = <Restarting p={p} at={at} />
  } else if (kind === 'failed') {
    body = <Failed p={p} />
  } else if (kind === 'approval') {
    body = <Approval p={p} />
  } else {
    const r = reasonLine(p, surface)
    body = (
      <div className="plugin-shell-note plugin-shell-reason">
        <p>{r.headline}</p>
        {r.detail !== null && <p className="muted plugin-shell-error">{r.detail}</p>}
      </div>
    )
  }
  return (
    <div className={`plugin-shell plugin-shell-${surface}`} data-plugin={id} data-state={kind}>
      {body}
    </div>
  )
}

/** `#/p/<id>[/<rest>]`: the plugin's full page. */
export function PluginPage({ id, rest }: { id: string; rest: string }) {
  // The frame sees the decoded route; the hash holds it percent-encoded.
  return <PluginShell id={id} surface="page" route={decodeRoute(rest)} />
}
