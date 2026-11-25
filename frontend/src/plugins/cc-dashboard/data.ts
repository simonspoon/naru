// The dashboard's data client: every call the pages made through api.ts is a
// `naru.call` to the plugin process, which answers with the same JSON the old
// endpoints did. Optional params are omitted, never sent as null (core rejects
// unknown or mistyped params). A failed call rejects with an Error carrying
// `.code`, and its message is what the pages print, as the old request() did.

import type { CcAssignment } from '../../types/CcAssignment'
import type { CcDashboard } from '../../types/CcDashboard'
import type { CcLive } from '../../types/CcLive'
import type { CcNodeText } from '../../types/CcNodeText'
import type { CcScorecard } from '../../types/CcScorecard'
import type { CcSessionDetail } from '../../types/CcSessionDetail'
import type { CcSessionGraph } from '../../types/CcSessionGraph'
import type { CcUsage } from '../../types/CcUsage'
import type { Project } from '../../types/Project'
import { naru } from './sdk'

async function call<T>(method: string, params: Record<string, unknown> = {}): Promise<T> {
  const sdk = await naru().ready
  return (await sdk.call(method, params)) as T
}

export const getCcDashboard = (window: string) => call<CcDashboard>('cc.dashboard', { window })

export const getProjectCcDashboard = (project: number, window: string) =>
  call<CcDashboard>('cc.project_dashboard', { project, window })

/** Blank bounds are omitted. */
export function getCcScorecard(since: string, until: string): Promise<CcScorecard> {
  const params: Record<string, unknown> = {}
  if (since !== '') params.since = since
  if (until !== '') params.until = until
  return call<CcScorecard>('cc.scorecard', params)
}

export const getCcLive = (minutes: number) => call<CcLive>('cc.live', { minutes })

export const getCcUsage = () => call<CcUsage>('cc.usage')

export const getCcSessionDetail = (id: string) => call<CcSessionDetail>('cc.session', { id })

export function getCcSessionGraph(id: string, limit?: number): Promise<CcSessionGraph> {
  return call<CcSessionGraph>('cc.session_graph', limit === undefined ? { id } : { id, limit })
}

export const getCcNodeText = (session: string, node: string) =>
  call<CcNodeText>('cc.node_text', { session, node })

export const putCcAssignment = (
  sessionId: string,
  agentId: string | null,
  projectId: number | null,
) =>
  call<CcAssignment[]>('cc.assign', {
    session_id: sessionId,
    agent_id: agentId,
    project_id: projectId,
  })

export const listProjects = () => call<Project[]>('projects.list')
