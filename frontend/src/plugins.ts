// Plugins in the UI (naru task 3024, docs/plugins.md sections 3 to 5): the pure
// half. `GET /api/plugins` is mapped here into nav rows, dock panel entries and
// the state a shell renders; the approval prompt and the frame bridge's message
// rules live here too, so the components stay thin and nothing below needs a
// DOM to be tested.
//
// Every string a plugin supplies (name, titles, last_error) is data. Nothing
// here builds markup, and the components render it as text nodes only.

import type { PluginPanelInfo } from './dockLayout'
import { pluginHash } from './pluginRoute'
import type { PluginState } from './types/PluginState'
import type { PluginStatus } from './types/PluginStatus'

export type Surface = 'page' | 'panel' | 'embed'

// --- Polling ---------------------------------------------------------------

export const POLL_FAST_MS = 2000
export const POLL_SLOW_MS = 20000

/** How long to wait before asking again: fast while a plugin being shown is not
 *  `running` (the shell is waiting for it) or any plugin is mid-start, slow
 *  otherwise. `list` null (no answer yet) is slow: nothing is shown for it. */
export function pollInterval(list: readonly PluginStatus[] | null, shown: readonly string[]): number {
  if (list === null) return POLL_SLOW_MS
  const waiting = list.some(
    (p) => p.status === 'starting' || p.status === 'backoff' || (shown.includes(p.id) && p.status !== 'running'),
  )
  return waiting ? POLL_FAST_MS : POLL_SLOW_MS
}

/** Whole seconds left of a retry countdown, `elapsedMs` after the poll that
 *  reported `retryMs`; never negative. */
export function retrySeconds(retryMs: number, elapsedMs: number): number {
  return Math.max(0, Math.ceil((retryMs - elapsedMs) / 1000))
}

// --- Nav rows and dock entries ---------------------------------------------

export type PluginDot = 'restarting' | 'error' | 'approval' | 'off'

/** The status dot a nav row carries: none while `running`. */
export function dotKind(status: PluginState): PluginDot | null {
  switch (status) {
    case 'running':
      return null
    case 'starting':
    case 'backoff':
      return 'restarting'
    case 'needs_approval':
      return 'approval'
    case 'disabled':
    case 'not_running':
      return 'off'
    default:
      return 'error'
  }
}

/** The plain words for a status, the dot's tooltip and the reason lines'. */
export function statusText(status: PluginState): string {
  switch (status) {
    case 'invalid':
      return 'invalid'
    case 'incompatible':
      return 'incompatible with this Naru'
    case 'disabled':
      return 'disabled'
    case 'needs_approval':
      return 'waiting for approval'
    case 'unavailable':
      return 'unavailable'
    case 'starting':
      return 'starting'
    case 'running':
      return 'running'
    case 'backoff':
      return 'restarting'
    case 'failed':
      return 'stopped after repeated crashes'
    case 'not_running':
      return 'not running'
  }
}

/** `panel`: the plugin also has a dock panel, which the nav row opens on the
 *  dock tiers instead of the page (naru task 3033). */
export type NavRow = { id: string; label: string; href: string; dot: PluginDot | null; title: string; panel: boolean }

function byName(a: PluginStatus, b: PluginStatus): number {
  return a.name.localeCompare(b.name) || a.id.localeCompare(b.id)
}

/** One row per plugin whose page is listed in the nav, in manifest-name order. */
export function navRows(list: readonly PluginStatus[]): NavRow[] {
  return list
    .filter((p) => p.ui?.page?.nav === true)
    .sort(byName)
    .map((p) => ({
      id: p.id,
      label: p.ui?.page?.title || p.name,
      href: pluginHash(p.id),
      dot: dotKind(p.status),
      title: p.status === 'running' ? p.name : `${p.name}: ${statusText(p.status)}`,
      panel: p.ui?.panel != null,
    }))
}

/** One dock panel per plugin with a `ui.panel`: `plugin:<id>`, titled by the manifest. */
export function dockPanelEntries(list: readonly PluginStatus[]): PluginPanelInfo[] {
  return list
    .filter((p) => p.ui?.panel != null)
    .sort(byName)
    .map((p) => ({ id: `plugin:${p.id}` as const, label: p.ui?.panel?.title || p.name }))
}

// --- The shell -------------------------------------------------------------

export type ShellKind = 'loading' | 'not-found' | 'frame' | 'restarting' | 'failed' | 'approval' | 'reason'

/** What a shell renders for `id` on `surface`. `list` null is "no answer yet",
 *  which is never "not found". A running plugin without that surface is a
 *  reason line, not a frame with nothing to load. */
export function shellKind(list: readonly PluginStatus[] | null, id: string, surface: Surface): ShellKind {
  if (list === null) return 'loading'
  const p = list.find((x) => x.id === id)
  if (p === undefined) return 'not-found'
  switch (p.status) {
    case 'running':
      return surfacePath(p, surface) === null ? 'reason' : 'frame'
    case 'starting':
    case 'backoff':
      return 'restarting'
    case 'failed':
      return 'failed'
    case 'needs_approval':
      return 'approval'
    default:
      return 'reason'
  }
}

/** The file a surface loads: the page's or the panel's path (`embed` is the page). */
export function surfacePath(p: PluginStatus, surface: Surface): string | null {
  const s = surface === 'panel' ? p.ui?.panel : p.ui?.page
  return s?.path ?? null
}

/** The one line a `reason` shell shows, and the manifest's reason under it. */
export function reasonLine(p: PluginStatus, surface: Surface): { headline: string; detail: string | null } {
  if (p.status === 'running') {
    return { headline: `${p.name} has no ${surface === 'panel' ? 'panel' : 'page'}.`, detail: null }
  }
  return { headline: `${p.name} is ${statusText(p.status)}.`, detail: p.last_error }
}

// --- Approval --------------------------------------------------------------

const PERMISSION_TEXT: Record<string, string> = {
  'cc.read': 'Read Claude Code telemetry, including session prompts and paths',
  'cc.assign': 'Attribute Claude Code sessions to projects',
  'projects.read': 'Read your projects, including their folders',
  'tasks.read': 'Read tasks and their notes',
  'tasks.write': 'Create, change and delete tasks',
  'kb.read': 'Read knowledge base notes',
  'kb.write': 'Write and merge knowledge base notes',
  'llm.run': 'Run Claude jobs through Naru',
  'agents.read': 'Read the agent list, feeds and transcripts',
  'agents.control': 'Start, stop and message agents',
  'pty.spawn': 'Open a shell in your workspace or a project folder (runs code)',
  'fs.project': 'Read and write files inside your projects',
}

const HIGH_IMPACT = new Set(['pty.spawn', 'fs.project', 'agents.control', 'llm.run'])

/** The doc's high-impact set: those four and every `*.write`. A permission this
 *  build does not know is treated as high impact. */
export function isHighImpact(permission: string): boolean {
  return HIGH_IMPACT.has(permission) || permission.endsWith('.write') || !(permission in PERMISSION_TEXT)
}

export type PermissionLine = { permission: string; text: string; highImpact: boolean }

export type ApprovalPrompt = {
  name: string
  id: string
  version: string
  entry: string
  /** An upgrade asking for more than was approved: only the new ones are listed. */
  upgrade: boolean
  intro: string
  lines: PermissionLine[]
}

export function approvalPrompt(p: PluginStatus): ApprovalPrompt {
  const upgrade = p.approved_permissions.length > 0 && p.new_permissions.length > 0
  const perms = upgrade ? p.new_permissions : p.permissions
  return {
    name: p.name,
    id: p.id,
    version: p.version,
    entry: p.entry.join(' '),
    upgrade,
    intro: upgrade ? `${p.name} also wants to:` : `${p.name} asks to:`,
    lines: perms.map((permission) => ({
      permission,
      text: PERMISSION_TEXT[permission] ?? `Use the ${permission} capability`,
      highImpact: isHighImpact(permission),
    })),
  }
}

// --- The frame bridge ------------------------------------------------------
//
// Frame to page: `{naru: 2, k, id, method, params?}`. Page to frame:
// `{naru: 2, id, result}`, `{naru: 2, id, error: {code, message}}` and the
// unsolicited `{naru: 2, event, data}`. A method starting `naru.` is the page's
// own (below); everything else is forwarded to the plugin's `ui.call`.

export type FrameRequest = { id: string | number; method: string; params: unknown }

const METHOD_MAX = 200
const ROUTE_MAX = 1024
const CONTEXT_MAX = 200

/** A frame's message as a request, or null for anything else. `key` is the
 *  per-mount key: a document the frame navigated to does not hold it. */
export function parseFrameMessage(data: unknown, key: string): FrameRequest | null {
  if (typeof data !== 'object' || data === null) return null
  const d = data as Record<string, unknown>
  if (d.naru !== 2 || d.k !== key) return null
  if (typeof d.method !== 'string' || d.method === '' || d.method.length > METHOD_MAX) return null
  if (typeof d.id !== 'string' && !(typeof d.id === 'number' && Number.isFinite(d.id))) return null
  return { id: d.id, method: d.method, params: d.params }
}

export type FrameAction =
  | { do: 'hello' }
  | { do: 'setRoute'; route: string }
  | { do: 'navigate'; hash: string }
  | { do: 'setContext'; label: string | null; detail: string | null }
  | { do: 'rpc' }
  | { do: 'error'; code: string; message: string }

function usage(message: string): FrameAction {
  return { do: 'error', code: 'usage', message }
}

function object(params: unknown): Record<string, unknown> | null {
  return typeof params === 'object' && params !== null && !Array.isArray(params) ? (params as Record<string, unknown>) : null
}

function optText(v: unknown): string | null | undefined {
  if (v === undefined || v === null) return null
  return typeof v === 'string' ? v.slice(0, CONTEXT_MAX) : undefined
}

/** What the page does for a request: one of its own `naru.*` verbs with its
 *  params checked, an rpc forward, or a refusal. */
export function classifyRequest(req: FrameRequest): FrameAction {
  if (!req.method.startsWith('naru.')) return { do: 'rpc' }
  const p = object(req.params)
  switch (req.method) {
    case 'naru.hello':
      return { do: 'hello' }
    case 'naru.setRoute': {
      const route = p?.route
      if (typeof route !== 'string' || route.length > ROUTE_MAX) return usage('route must be a string')
      return { do: 'setRoute', route }
    }
    case 'naru.navigate': {
      const hash = p?.hash
      if (typeof hash !== 'string' || !hash.startsWith('#/') || hash.length > ROUTE_MAX) {
        return usage('hash must be a string starting with #/')
      }
      return { do: 'navigate', hash }
    }
    case 'naru.setContext': {
      const label = optText(p?.label)
      const detail = optText(p?.detail)
      if (label === undefined || detail === undefined) return usage('label and detail must be strings')
      return { do: 'setContext', label, detail }
    }
    default:
      return usage(`unknown method ${req.method}`)
  }
}

export type Reply =
  | { naru: 2; id: string | number; result: unknown }
  | { naru: 2; id: string | number; error: { code: string; message: string } }

export function okReply(id: string | number, result: unknown): Reply {
  return { naru: 2, id, result }
}

export function errorReply(id: string | number, code: string, message: string): Reply {
  return { naru: 2, id, error: { code, message } }
}

export type FrameEvent = { naru: 2; event: 'route' | 'theme'; data: unknown }

export function eventMessage(event: FrameEvent['event'], data: unknown): FrameEvent {
  return { naru: 2, event, data }
}
