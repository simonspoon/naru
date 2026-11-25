// Typed fetch wrapper over the mesa REST API. All payload types are
// generated from the Rust domain types by ts-rs (src/types/) — do not
// hand-write payload shapes here (spec Requirement 12).

// The runtime imports here are decisions tested elsewhere, so they are not
// rebuilt inline: the unregister query (which of the two fields narrow the
// call, `libraryHooks.test.ts`) and the script-run stream's NDJSON line
// cutting (`scriptRun.test.ts`).
import { hookPath, unregisterHookQuery, type HookRef } from './libraryHooks'
import { scorecardQuery } from './ccScorecard'
import type { RunJob, RunShown } from './runEvents'
import { parseWatchLine, type FilesWatchEvent } from './filesWatch'
import { finishNdjson, parseEvent, splitNdjson } from './scriptRun'

import type { PluginStatus } from './types/PluginStatus'
import type { ImportResolution } from './libraryImport'
import type { KbNoteInfo, KbUsage } from './kbFront'

import { downloadName } from './workflowImport'
import type { WorkflowImportResult } from './types/WorkflowImportResult'

import type { AgentSession } from './types/AgentSession'
import type { Artifact } from './types/Artifact'
import type { ArtifactSummary } from './types/ArtifactSummary'
import type { Attachment } from './types/Attachment'
import type { CcAssignment } from './types/CcAssignment'
import type { CcDashboard } from './types/CcDashboard'
import type { AgentOrbit } from './types/AgentOrbit'
import type { CcLive } from './types/CcLive'
import type { CcScorecard } from './types/CcScorecard'
import type { CcNodeText } from './types/CcNodeText'
import type { CcSessionChat } from './types/CcSessionChat'
import type { CcSessionDetail } from './types/CcSessionDetail'
import type { CcSessionGraph } from './types/CcSessionGraph'
import type { CcUsage } from './types/CcUsage'
import type { ConfigCommand } from './types/ConfigCommand'
import type { ConfigKeymap } from './types/ConfigKeymap'
import type { ConfigPrice } from './types/ConfigPrice'
import type { ConfigSpeech } from './types/ConfigSpeech'
import type { AddedVoice } from './types/AddedVoice'
import type { ConfigListen } from './types/ConfigListen'
import type { ConfigAmbient } from './types/ConfigAmbient'
import type { VoiceClip, VoiceGuard, VoicePeople, VoicePerson } from './voicePeople'
import type { AudioTestResult } from './types/AudioTestResult'
import type { ConfigAudio } from './types/ConfigAudio'
import type { ConfigAppearance } from './types/ConfigAppearance'
import type { MarkSkinRecord } from './types/MarkSkinRecord'
import type { MarkSkinSummary } from './types/MarkSkinSummary'
import type { Theme } from './types/Theme'
import type { ThemePreview } from './types/ThemePreview'
import type { ThemeSlots } from './types/ThemeSlots'
import type { TranscribeStatus } from './types/TranscribeStatus'
import type { ConfigLive } from './types/ConfigLive'
import type { LiveNotebookEntry } from './types/LiveNotebookEntry'
import type { ConfigServe } from './types/ConfigServe'
import type { ConfigWatchers } from './types/ConfigWatchers'
import type { DirEntry } from './types/DirEntry'
import type { DirListing } from './types/DirListing'
import type { FileContentView } from './types/FileContentView'
import type { FileTreeEntry } from './types/FileTreeEntry'
import type { GitCommitDetail } from './types/GitCommitDetail'
import type { ProjectGitBranches } from './types/ProjectGitBranches'
import type { ProjectGitStashes } from './types/ProjectGitStashes'
import type { ProjectGitWorktreeDetails } from './types/ProjectGitWorktreeDetails'
import type { GitCommitFile } from './types/GitCommitFile'
import type { GitFileDiff } from './types/GitFileDiff'
import type { GitRepoView } from './types/GitRepoView'
import type { GitCommitResult } from './types/GitCommitResult'
import type { GitRefResult } from './types/GitRefResult'
import type { GitBranchDeleteResult } from './types/GitBranchDeleteResult'
import type { ProjectGitCommitInfo } from './types/ProjectGitCommitInfo'
import type { InboxItem } from './types/InboxItem'
import type { InboxKind } from './types/InboxKind'
import type { LibraryBundle } from './types/LibraryBundle'
import type { LibraryHookStatus } from './types/LibraryHookStatus'
import type { LibraryOrphanHook } from './types/LibraryOrphanHook'
import type { LibraryImportResult } from './types/LibraryImportResult'
import type { LibraryImportRow } from './types/LibraryImportRow'
import type { LibraryItem } from './types/LibraryItem'
import type { LibraryKind } from './types/LibraryKind'
import type { LibraryScope } from './types/LibraryScope'
import type { LibrarySyncResult } from './types/LibrarySyncResult'
import type { LibrarySyncRow } from './types/LibrarySyncRow'
import type { LibraryVersion } from './types/LibraryVersion'
import type { LiveBoard } from './types/LiveBoard'
import type { LiveBoardHistoryEntry } from './types/LiveBoardHistoryEntry'
import type { LiveBoardHistoryPage } from './types/LiveBoardHistoryPage'
import type { LiveBoardSummary } from './types/LiveBoardSummary'
import type { LiveContext } from './types/LiveContext'
import type { LiveNotice } from './types/LiveNotice'
import type { LiveSession } from './types/LiveSession'
import type { LiveState } from './types/LiveState'
import type { LiveTranscript } from './types/LiveTranscript'
import type { LiveTurn } from './types/LiveTurn'
import type { LiveWindow } from './types/LiveWindow'
import type { NaruVersion } from './types/NaruVersion'
import type { ModelRates } from './types/ModelRates'
import type { ProjectFileNames } from './types/ProjectFileNames'
import type { ProjectFileSearch } from './types/ProjectFileSearch'
import type { ProjectFileTree } from './types/ProjectFileTree'
import type { LogFilters } from './gitSearch'
import type { ProjectGitLog } from './types/ProjectGitLog'
import type { ProjectGitRepos } from './types/ProjectGitRepos'
import type { ProjectGitStatus } from './types/ProjectGitStatus'
import type { ProjectGitView } from './types/ProjectGitView'
import type { ProjectVersion } from './types/ProjectVersion'
import type { Priority } from './types/Priority'
import type { Project } from './types/Project'
import type { ProjectCounts } from './types/ProjectCounts'
import type { Script } from './types/Script'
import type { ScriptArg } from './types/ScriptArg'
import type { ScriptRunEvent } from './types/ScriptRunEvent'
import type { ScriptRunRecord } from './types/ScriptRunRecord'
import type { Status } from './types/Status'
import type { SystemInfo } from './types/SystemInfo'
import type { SystemStats } from './types/SystemStats'
import type { AudioModels } from './types/AudioModels'
import type { Task } from './types/Task'
import type { TaskNote } from './types/TaskNote'
import type { TaskReceipt } from './types/TaskReceipt'
import type { TaskSummary } from './types/TaskSummary'
import type { VoiceDesign } from './types/VoiceDesign'
import type { VoiceExport } from './types/VoiceExport'
import type { Workflow } from './types/Workflow'
import type { WorkflowType } from './types/WorkflowType'
import type { WorkflowEdge } from './types/WorkflowEdge'
import type { WorkflowEdgeKind } from './types/WorkflowEdgeKind'
import type { WorkflowLogEntry } from './types/WorkflowLogEntry'
import type { WorkflowNode } from './types/WorkflowNode'
import type { WorkflowNodeKind } from './types/WorkflowNodeKind'
import type { WorkflowGate } from './types/WorkflowGate'
import type { WorkflowRevision } from './types/WorkflowRevision'
import type { WorkflowRun } from './types/WorkflowRun'
import type { WorkflowBuiltinUpdate } from './types/WorkflowBuiltinUpdate'
import type { WorkflowView } from './types/WorkflowView'

/** Error body shape shared by the API and CLI: {"error": {"code", "message"}}. */
export class ApiError extends Error {
  code: string
  status: number

  constructor(code: string, message: string, status: number) {
    super(message)
    this.code = code
    this.status = status
  }
}

function jsonInit(method: string, body: unknown): RequestInit {
  return {
    method,
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify(body),
  }
}

/** The `ApiError` a failed response describes, whatever it answered with. */
async function apiErrorFrom(res: Response): Promise<ApiError> {
  let code = 'http_error'
  let message = `${res.status} ${res.statusText}`
  try {
    const body = (await res.json()) as {
      error?: { code?: string; message?: string }
    }
    if (body.error?.code) code = body.error.code
    if (body.error?.message) message = body.error.message
  } catch {
    // non-JSON error body: keep the HTTP status line as the message
  }
  return new ApiError(code, message, res.status)
}

async function request<T>(path: string, init?: RequestInit): Promise<T> {
  const res = await fetch(path, {
    ...init,
    headers: { Accept: 'application/json', ...init?.headers },
  })
  if (!res.ok) throw await apiErrorFrom(res)
  return (await res.json()) as T
}

export interface TaskFilters {
  project?: number
  status?: Status
  tag?: string
  unblocked?: boolean
  /** `YYYY-MM-DD HH:MM:SS` UTC: only tasks updated at or after it. */
  updatedSince?: string
}

/**
 * Lists projects. Default excludes archived projects (matches CLI/API
 * default): every existing caller keeps calling `listProjects()` unedited
 * and inherits the exclusion. Pass `true` to include archived ones too
 * (the sidebar's "archived (N)" group).
 */
export function listProjects(includeArchived = false): Promise<Project[]> {
  return request(
    `/api/projects${includeArchived ? '?include_archived=true' : ''}`,
  )
}

/** Every project's task counts, open questions and bounces, archived
 *  included, for the Projects panel (naru task 2808). */
export function getProjectCounts(): Promise<ProjectCounts[]> {
  return request('/api/projects/counts')
}

export function getProject(id: number): Promise<Project> {
  return request(`/api/projects/${id}`)
}

export function listTasks(filters: TaskFilters = {}): Promise<TaskSummary[]> {
  const params = new URLSearchParams()
  if (filters.project !== undefined) params.set('project', String(filters.project))
  if (filters.status !== undefined) params.set('status', filters.status)
  if (filters.tag !== undefined && filters.tag !== '') params.set('tag', filters.tag)
  if (filters.unblocked) params.set('unblocked', 'true')
  if (filters.updatedSince) params.set('updated_since', filters.updatedSince)
  const qs = params.toString()
  return request(`/api/tasks${qs ? `?${qs}` : ''}`)
}

export function getTask(id: number): Promise<Task> {
  return request(`/api/tasks/${id}`)
}

/** Moves a task to a new status (kanban drop): PATCH /api/tasks/:id. */
export function updateTaskStatus(id: number, status: Status): Promise<Task> {
  return request(`/api/tasks/${id}`, {
    method: 'PATCH',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify({ status }),
  })
}

/**
 * Board drag-and-drop (spec 328): sets the dropped card's manual order,
 * and its status too when the drop also changed columns.
 */
export function updateTaskPosition(
  id: number,
  status: Status | undefined,
  sortOrder: number,
): Promise<Task> {
  return request(`/api/tasks/${id}`, {
    method: 'PATCH',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify({ status, sort_order: sortOrder }),
  })
}

/** The full task objects `id` is directly blocked by. */
export function listDependencies(id: number): Promise<Task[]> {
  return request(`/api/tasks/${id}/dependencies`)
}

// Mutation request shapes. These are inputs to PATCH/POST, not API payload
// mirrors, so they are hand-written (responses use the generated types).
// PATCH semantics: an absent field is left unchanged (JSON.stringify drops
// `undefined`), an explicit `null` clears it.

export interface ProjectPatch {
  name?: string
  description?: string | null
  local_path?: string | null
  /** Manual nav position; the column is NOT NULL, so there is no `| null`
   *  clear here the way the free-text fields have one. */
  sort_order?: number
  /** Parent project (task 668); `null` detaches to top level. A cycle is a
   *  409, an unknown parent a 422. */
  parent_id?: number | null
  /** Shared project notebook (task 1550): this project owns the notebook of
   *  every folder under its path. */
  shared_notebook?: boolean
}

export interface TaskCreate {
  project_id: number
  /** Required: a task's description is its identity, and its first line is
   *  the `name` every surface renders. */
  description: string
  status?: Status
  priority?: Priority
  tags?: string[]
  parent_id?: number
}

export interface TaskPatch {
  /** Replace-only: the description is the task's identity, so there is no
   *  `null` clear — the server answers one with a 422. */
  description?: string
  status?: Status
  priority?: Priority
  tags?: string[]
  // Long-text fields; `null` clears, omitting leaves the stored value alone
  // (the server's `double_option`).
  acceptance?: string | null
  artifact?: string | null
  result?: string | null
  sort_order?: number
}

export function createProject(
  name: string,
  description?: string,
  local_path?: string,
): Promise<Project> {
  return request(
    '/api/projects',
    jsonInit('POST', { name, description, local_path }),
  )
}

export function updateProject(id: number, patch: ProjectPatch): Promise<Project> {
  return request(`/api/projects/${id}`, jsonInit('PATCH', patch))
}

/** Returns the destroyed records: the project, the subprojects the cascade
 *  took with it (task 668; `[]` for a leaf) and all their tasks. */
export function deleteProject(
  id: number,
): Promise<{ project: Project; subprojects: Project[]; tasks: Task[] }> {
  return request(`/api/projects/${id}`, {
    method: 'DELETE',
    // No body, but the server's guard requires JSON Content-Type on all
    // mutating methods (src/api.rs Requirement 7 middleware).
    headers: { 'Content-Type': 'application/json' },
  })
}

/** Hides the project from default lists/pickers; reversible, no cascade. */
export function archiveProject(id: number): Promise<Project> {
  return request(`/api/projects/${id}/archive`, jsonInit('POST', {}))
}

/** Reverses `archiveProject`. */
export function unarchiveProject(id: number): Promise<Project> {
  return request(`/api/projects/${id}/unarchive`, jsonInit('POST', {}))
}

export function createTask(body: TaskCreate): Promise<Task> {
  return request('/api/tasks', jsonInit('POST', body))
}

export function updateTask(id: number, patch: TaskPatch): Promise<Task> {
  return request(`/api/tasks/${id}`, jsonInit('PATCH', patch))
}

/** Moves a top-level task and its subtasks to another project (naru task 2729). */
export function moveTask(id: number, projectId: number): Promise<Task> {
  return request(`/api/tasks/${id}/move`, jsonInit('POST', { project_id: projectId }))
}

/** Returns the destroyed records: the task plus all cascaded subtasks. */
export function deleteTask(id: number): Promise<Task[]> {
  return request(`/api/tasks/${id}`, {
    method: 'DELETE',
    headers: { 'Content-Type': 'application/json' },
  })
}

// ---- notes (a task's append-only notes, naru task 1724) ----

export function listTaskNotes(id: number): Promise<TaskNote[]> {
  return request(`/api/tasks/${id}/notes`)
}

export function addTaskNote(id: number, body: string): Promise<TaskNote> {
  return request(`/api/tasks/${id}/notes`, jsonInit('POST', { body }))
}

// ---- receipt (a task's frozen work record, task 920) ----

/**
 * A task's work receipt (spec D1–D6) — the frozen record of the commits made
 * while it was claimed, plus a diff summary and best-effort transcript link.
 * Most tasks have none: a task closed without ever being claimed, or whose
 * project has no `local_path`, generates nothing, and that is the ordinary
 * case, not a failure — a 404 here resolves to `null` rather than throwing.
 * Every other error still throws (`ApiError`), same as any other route.
 */
export async function getTaskReceipt(id: number): Promise<TaskReceipt | null> {
  try {
    return await request(`/api/tasks/${id}/receipt`)
  } catch (e) {
    if (e instanceof ApiError && e.status === 404) return null
    throw e
  }
}

/** Sets the receipt's human `note` (`null` clears it) — the one field meant
 * to be hand-written. Marks the receipt `edited` (spec D6). */
export function updateTaskReceipt(
  id: number,
  note: string | null,
): Promise<TaskReceipt> {
  return request(`/api/tasks/${id}/receipt`, jsonInit('PATCH', { note }))
}

/** Destroys the receipt. Returns the destroyed record. */
export function deleteTaskReceipt(id: number): Promise<TaskReceipt> {
  return request(`/api/tasks/${id}/receipt`, jsonDelete())
}

/** Recomputes the machine fields (commits, stat, branch, session) from the
 * task's original claim window; preserves the human `note` and `edited`
 * flag untouched (spec D6). */
export function regenerateTaskReceipt(id: number): Promise<TaskReceipt> {
  return request(`/api/tasks/${id}/receipt/regenerate`, jsonInit('POST', {}))
}

// ---- attachments (files attached to a task) ----

/** A task's attachments (metadata only — never content bytes). */
export function listAttachments(taskId: number): Promise<Attachment[]> {
  return request(`/api/tasks/${taskId}/attachments`)
}

export interface AttachmentCreate {
  filename: string
  /** Base64-encoded file content (no `data:` prefix). Not FormData/multipart
   * — the API only accepts base64-in-JSON, a deliberate CSRF-preserving
   * decision (arch.md §4): the mutating-method Content-Type gate only allows
   * `application/json`, which a plain HTML form cannot set. */
  content_base64: string
  author?: string
}

export function createAttachment(
  taskId: number,
  body: AttachmentCreate,
): Promise<Attachment> {
  return request(`/api/tasks/${taskId}/attachments`, jsonInit('POST', body))
}

/** Returns the destroyed attachment. */
export function deleteAttachment(id: number): Promise<Attachment> {
  return request(`/api/attachments/${id}`, jsonDelete())
}

/** Raw-bytes download/preview URL — used directly as `<a href>`/`<img src>`,
 * no further encoding needed (arch.md §4). */
export function attachmentDownloadUrl(id: number): string {
  return `/api/attachments/${id}/download`
}

/** Git status of each project's local_path; projects without a repo omitted. */
export function getGitStatus(): Promise<ProjectGitStatus[]> {
  return request('/api/git-status')
}

/** Naru's own version (the running binary's CARGO_PKG_VERSION). */
export function getNaruVersion(): Promise<NaruVersion> {
  return request('/api/version')
}

/**
 * A live reading of the host the server runs on (memory, CPU, disk, GPU).
 * Derived per request and never stored; any value the host will not report
 * comes back `null`, never a zero, so the page must not draw the two alike.
 */
export function getSystemInfo(): Promise<SystemInfo> {
  return request('/api/system')
}

/** The newest host sample plus a short history, for the watcher's sparklines. */
export function getSystemStats(): Promise<SystemStats> {
  return request('/api/system/stats')
}

/**
 * The models the naru-audio daemon has loaded (naru task 1910). `models` is
 * `null` when the engine is legacy or the daemon cannot be asked.
 */
export function getAudioModels(): Promise<AudioModels> {
  return request('/api/system/audio-models')
}

/**
 * The app version in the project's local_path, read out of its manifest
 * (Cargo.toml, then package.json, then pyproject.toml). Decoration for the
 * project header: no folder / no manifest is `{version: null, source: null}`,
 * never an error.
 */
export function getProjectVersion(id: number): Promise<ProjectVersion> {
  return request(`/api/projects/${id}/version`)
}

/**
 * Working-tree view of the project's local_path repo: branch summary plus the
 * changed/untracked file list, plus every worktree of that repo. Empty states
 * are data, never errors: path null = no local_path; path set + repo null =
 * folder gone / not a repo. `worktree` selects which worktree `repo`
 * reflects (must be one of the response's own `worktrees[].path`); omitted =
 * the project's `local_path`.
 */
export function getProjectGit(
  id: number,
  worktree?: string,
  repo?: string,
): Promise<ProjectGitView> {
  return request(`/api/projects/${id}/git${gitQuery({ worktree, repo })}`)
}

/** Query string from the defined members (`?a=1&b=2`), or ''. `repo` selects
 * one of the repos `getProjectGitRepos` lists (omitted = the project folder's
 * own repo) on every git read below that takes it. */
function gitQuery(p: Record<string, string | undefined>): string {
  const q = new URLSearchParams()
  for (const [k, v] of Object.entries(p)) if (v) q.set(k, v)
  const s = q.toString()
  return s === '' ? '' : `?${s}`
}

/** Git repos discovered under the project's local_path (the folder itself
 * first, when it is one). Empty = no folder, dead folder or none found. */
export function getProjectGitRepos(id: number): Promise<ProjectGitRepos> {
  return request(`/api/projects/${id}/git/repos`)
}

/**
 * Unified diff (vs HEAD; untracked files as all-added) for one path from the
 * status list. Non-listed paths are 404 — the UI only asks for listed files.
 * `worktree` scopes both the status list and the diff read to that worktree
 * (same selector as getProjectGit).
 */
export function getProjectGitDiff(
  id: number,
  path: string,
  worktree?: string,
  repo?: string,
  staged?: boolean,
): Promise<GitFileDiff> {
  // `staged` omitted = the plain unified diff (a conflicted file's markers);
  // true = the index against HEAD, false = the working tree against the index.
  return request(
    `/api/projects/${id}/git/diff${gitQuery({
      path,
      worktree,
      repo,
      staged: staged === undefined ? undefined : String(staged),
    })}`,
  )
}

/** Body of the working-tree write routes (naru task 2738). `worktree` is the
 * explicit path of the selected worktree and is never omitted; stage and
 * unstage take exactly one of `paths` / `all`, discard takes `paths` only. */
export interface GitWriteBody {
  worktree: string
  repo?: string
  paths?: string[]
  all?: true
  /** Discard only, where the server requires it: sent only after the person
   * confirmed (naru task 2802). */
  confirm?: true
}

/** Stage paths (or everything) in one worktree; answers its fresh view. */
export function stageProjectGit(id: number, body: GitWriteBody): Promise<GitRepoView> {
  return request(`/api/projects/${id}/git/stage`, jsonInit('POST', body))
}

/** Unstage paths (or everything) in one worktree; answers its fresh view. */
export function unstageProjectGit(id: number, body: GitWriteBody): Promise<GitRepoView> {
  return request(`/api/projects/${id}/git/unstage`, jsonInit('POST', body))
}

/** DESTRUCTIVE: reset tracked files to the staged copy and delete untracked
 * ones. Call it only through `createGitActions` (gitActions.ts), which asks the
 * person first; a test pins that this is its only caller. */
export function discardProjectGit(id: number, body: GitWriteBody): Promise<GitRepoView> {
  return request(`/api/projects/${id}/git/discard`, jsonInit('POST', body))
}

/** Body of the hunk / line write routes (naru task 2739). `digest` is the
 * `GitFileDiff.digest` the client rendered from; each `hunks` entry is a hunk's
 * 0-based index, whole when `lines` is absent, else the 0-based body-line
 * indices inside it. */
export interface GitHunkBody {
  worktree: string
  repo?: string
  path: string
  digest: string
  hunks: { index: number; lines?: number[] }[]
  /** discard-hunks only, where the server requires it: sent only after the
   * person confirmed (naru task 2802). */
  confirm?: true
}

/** Stage hunks or lines of the unstaged diff; answers the worktree's fresh view. */
export function stageProjectGitHunks(id: number, body: GitHunkBody): Promise<GitRepoView> {
  return request(`/api/projects/${id}/git/stage-hunks`, jsonInit('POST', body))
}

/** Unstage hunks or lines of the staged diff; answers the worktree's fresh view. */
export function unstageProjectGitHunks(id: number, body: GitHunkBody): Promise<GitRepoView> {
  return request(`/api/projects/${id}/git/unstage-hunks`, jsonInit('POST', body))
}

/** DESTRUCTIVE: drop hunks or lines from the working file. Call it only through
 * `createGitActions` (gitActions.ts), which asks the person first. */
export function discardProjectGitHunks(id: number, body: GitHunkBody): Promise<GitRepoView> {
  return request(`/api/projects/${id}/git/discard-hunks`, jsonInit('POST', body))
}

/** What the commit box needs before committing (naru task 2740): branch, HEAD,
 * upstream, author identity, operation, git's prepared message. Never cached
 * server-side. `worktree` / `repo` select like `getProjectGit`. */
export function getProjectGitCommitInfo(
  id: number,
  worktree?: string,
  repo?: string,
): Promise<ProjectGitCommitInfo> {
  return request(`/api/projects/${id}/git/commit-info${gitQuery({ worktree, repo })}`)
}

/** Body of the commit route (naru task 2740). `worktree` is the explicit path
 * and never omitted; `expected_head` is required with `amend` (the `head.hash`
 * the message was loaded from); `allow_published` only after the person
 * confirmed amending a commit that is already on a remote branch, and
 * `allow_merge` only after they confirmed amending a merge commit;
 * `staged_digest` is the `GitRepoView.staged_digest` of the staged list shown
 * (naru task 2801). */
export interface GitCommitBody {
  worktree: string
  repo?: string
  message: string
  staged_digest: string
  amend?: boolean
  expected_head?: string
  allow_published?: boolean
  allow_merge?: boolean
}

/** Commit (or amend HEAD) in one worktree. Call it only through
 * `createGitActions` (gitActions.ts), which asks first for a published or merge amend;
 * a test pins that this is its only caller. */
export function commitProjectGit(id: number, body: GitCommitBody): Promise<GitCommitResult> {
  return request(`/api/projects/${id}/git/commit`, jsonInit('POST', body))
}

/** Bodies of the branch and stash write routes (naru task 2741). `worktree` is
 * the explicit path of the selected worktree and is never omitted; `repo` only
 * when the tab has one. Optional keys are left out unless set. */
interface GitRefBase {
  worktree: string
  repo?: string
}
export interface GitBranchCreateBody extends GitRefBase {
  name: string
  /** A sha (History's selected commit). */
  from_commit?: string
  /** A remote branch row's `name`: "create local branch from this". */
  from_remote?: string
  switch?: true
}
export interface GitBranchSwitchBody extends GitRefBase {
  name: string
  /** Stash everything (untracked too) first; only the explicit "Stash and switch". */
  stash?: true
}
export interface GitBranchRenameBody extends GitRefBase {
  name: string
  new_name: string
}
export interface GitBranchDeleteBody extends GitRefBase {
  name: string
  /** Only after the person confirmed the unmerged commits; needs `expected_hash`. */
  force?: true
  expected_hash?: string
}
export interface GitStashPushBody extends GitRefBase {
  message?: string
  include_untracked?: true
}
/** `index` and `hash` come from the `GitStash` row the person saw. */
export interface GitStashEntryBody extends GitRefBase {
  index: number
  hash: string
  /** Only after the person confirmed (naru task 2802): the server requires it
   * for a drop, and for an apply or pop onto uncommitted changes. */
  confirm?: true
}

export function createProjectGitBranch(id: number, body: GitBranchCreateBody): Promise<GitRefResult> {
  return request(`/api/projects/${id}/git/branch-create`, jsonInit('POST', body))
}

/** Never forces. Call it only through `createGitRefActions` (gitActions.ts). */
export function switchProjectGitBranch(id: number, body: GitBranchSwitchBody): Promise<GitRefResult> {
  return request(`/api/projects/${id}/git/branch-switch`, jsonInit('POST', body))
}

export function renameProjectGitBranch(id: number, body: GitBranchRenameBody): Promise<GitRefResult> {
  return request(`/api/projects/${id}/git/branch-rename`, jsonInit('POST', body))
}

/** DESTRUCTIVE: delete a local branch, and with `force` even an unmerged one.
 * Call it only through `createGitRefActions` (gitActions.ts), which asks the
 * person first (twice before a force); a test pins that this is its only caller. */
export function deleteProjectGitBranch(
  id: number,
  body: GitBranchDeleteBody,
): Promise<GitBranchDeleteResult> {
  return request(`/api/projects/${id}/git/branch-delete`, jsonInit('POST', body))
}

export function pushProjectGitStash(id: number, body: GitStashPushBody): Promise<GitRefResult> {
  return request(`/api/projects/${id}/git/stash-push`, jsonInit('POST', body))
}

export function applyProjectGitStash(id: number, body: GitStashEntryBody): Promise<GitRefResult> {
  return request(`/api/projects/${id}/git/stash-apply`, jsonInit('POST', body))
}

/** Applies, then removes the entry. Call it only through `createGitRefActions`. */
export function popProjectGitStash(id: number, body: GitStashEntryBody): Promise<GitRefResult> {
  return request(`/api/projects/${id}/git/stash-pop`, jsonInit('POST', body))
}

/** DESTRUCTIVE: remove a stash entry. Call it only through
 * `createGitRefActions` (gitActions.ts), which asks the person first. */
export function dropProjectGitStash(id: number, body: GitStashEntryBody): Promise<GitRefResult> {
  return request(`/api/projects/${id}/git/stash-drop`, jsonInit('POST', body))
}

/** Recent commit log for the project's local_path repo, or for one of its
 * worktrees when `worktree` selects one (same selector as getProjectGit — a
 * worktree has its own HEAD, so its log is its own branch's). Empty states are
 * data, never errors: path null = no local_path; path set + commits null =
 * folder gone / not a repo; commits = [] = a real repo with no commits yet.
 * A page is 100 commits: `skip` is the offset of the next page
 * (`skip + commits.length`) while `has_more`; `all` walks every ref.
 * `filters` narrow the whole history on the server (naru task 2736). */
export function getProjectGitLog(
  id: number,
  worktree?: string,
  repo?: string,
  opts?: {
    all?: boolean
    skip?: number
    filters?: LogFilters
    /** A branch row's `name` (local or remote): that branch's log, not the
     * worktree's HEAD. Never together with `all` (422). */
    branch?: string
    /** Which namespace `branch` is in, so `origin/main` is not read as a
     * local branch of that name. Sent as `branch_kind`. */
    branchKind?: 'local' | 'remote'
  },
): Promise<ProjectGitLog> {
  // Blank filters are dropped by gitQuery; the server reads them as absent too.
  const f = opts?.filters
  return request(
    `/api/projects/${id}/git/log${gitQuery({
      worktree,
      repo,
      all: opts?.all ? 'true' : undefined,
      skip: opts?.skip ? String(opts.skip) : undefined,
      branch: opts?.branch,
      branch_kind: opts?.branch ? opts?.branchKind : undefined,
      q: f?.q.trim(),
      author: f?.author.trim(),
      path: f?.path.trim(),
      since: f?.since.trim(),
      until: f?.until.trim(),
    })}`,
  )
}

/** The slow per-worktree facts (changed count, ahead/behind the main
 * checkout's branch, HEAD subject/date), one entry per worktree keyed by
 * `path`; the cheap worktree list is `getProjectGit`'s. Ladder: path null =
 * no local_path; details null = folder gone / not a repo. Ahead/behind is as
 * of the last fetch (Naru never fetches). Takes no worktree: it covers all. */
export function getProjectGitWorktreeDetails(
  id: number,
  repo?: string,
): Promise<ProjectGitWorktreeDetails> {
  return request(`/api/projects/${id}/git/worktrees${gitQuery({ repo })}`)
}

/** Every local and remote branch (one git call server-side). `is_head` and
 * `merged` are relative to the selected worktree. branches null = no
 * local_path / folder gone / not a repo. */
export function getProjectGitBranches(
  id: number,
  worktree?: string,
  repo?: string,
): Promise<ProjectGitBranches> {
  return request(`/api/projects/${id}/git/branches${gitQuery({ worktree, repo })}`)
}

/** The repo's stashes, newest first; a stash's `hash` works with
 * getProjectGitCommit / ...CommitFiles / ...CommitDiff (tracked changes
 * only: `-u` untracked files are not shown). stashes null = no local_path /
 * folder gone / not a repo. */
export function getProjectGitStashes(
  id: number,
  repo?: string,
): Promise<ProjectGitStashes> {
  return request(`/api/projects/${id}/git/stashes${gitQuery({ repo })}`)
}

/** One commit's header and full message (the History detail panel). 404s on
 * an unknown/invalid sha, like getProjectGitCommitFiles. */
export function getProjectGitCommit(
  id: number,
  sha: string,
  repo?: string,
): Promise<GitCommitDetail> {
  return request(
    `/api/projects/${id}/git/commits/${encodeURIComponent(sha)}${gitQuery({ repo })}`,
  )
}

/** Commit history for ONE file under the project's local_path — backs the
 * Files tab's History pane. Same `ProjectGitLog` shape and empty-state ladder
 * as `getProjectGitLog` above, with one extra reading: `commits = []` here
 * means the file itself has no commits yet (untracked / never committed),
 * not that the repo is empty. 404s on a path that doesn't resolve inside
 * local_path. Takes no worktree — unlike the whole-repo log, since the Files
 * tab browses local_path's own tree. */
export function getProjectGitFileLog(
  id: number,
  path: string,
): Promise<ProjectGitLog> {
  return request(
    `/api/projects/${id}/git/file-log?path=${encodeURIComponent(path)}`,
  )
}

/** Files changed in one commit. 404s (surfaced as a thrown/rejected error
 * by `request`, same as any other endpoint) on an unknown/invalid sha. */
export function getProjectGitCommitFiles(
  id: number,
  sha: string,
  repo?: string,
): Promise<GitCommitFile[]> {
  return request(
    `/api/projects/${id}/git/commits/${encodeURIComponent(sha)}/files${gitQuery({ repo })}`,
  )
}

/** Unified diff of one file as of one commit. `path` must come from that
 * SAME commit's own getProjectGitCommitFiles() result — passing a
 * working-tree path that wasn't touched by this commit 404s. */
export function getProjectGitCommitDiff(
  id: number,
  sha: string,
  path: string,
  repo?: string,
): Promise<GitFileDiff> {
  return request(
    `/api/projects/${id}/git/commits/${encodeURIComponent(sha)}/diff${gitQuery({ path, repo })}`,
  )
}

// ---- fs (server-side directory listing, backs the new-project folder picker) ----

/**
 * Directories under `path` (or the server's `$HOME` if omitted). Directories
 * only, one level deep — used to drive the new-project folder-picker's
 * navigation (breadcrumb via `parent`, click-to-enter via each entry's
 * `path`). Loopback-gated server-side, but same-origin fetches from the web
 * UI clear that transparently.
 */
export function listFsDirs(path?: string): Promise<DirListing> {
  const qs = path !== undefined ? `?path=${encodeURIComponent(path)}` : ''
  return request(`/api/fs/dirs${qs}`)
}

/**
 * Creates one folder named `name` directly inside the absolute directory
 * `path`, so a project can be started in a folder that doesn't exist yet.
 * `name` must be a single folder name, not a path (`validation` otherwise);
 * an already-taken name is `conflict`. Echoes the new directory as a
 * `DirEntry` identical in shape to the ones `listFsDirs` returns, so the
 * picker can navigate straight into it.
 */
export function createFsDir(path: string, name: string): Promise<DirEntry> {
  return request('/api/fs/dirs', jsonInit('POST', { path, name }))
}

// ---- files (read-only file tree + content, local_path-anchored) ----

/**
 * One directory level of a project's file tree, rooted at local_path:
 * `local_path` itself when `path` is omitted, else the subdirectory `path`
 * resolves to (mesa task 410's lazy per-directory walk — a call never
 * returns more than one level). Empty states are data, never errors: path
 * null = no local_path; path set + tree null = folder gone / unreadable;
 * tree = [] = a real, empty (or fully-excluded) directory.
 */
export function getProjectFiles(
  id: number,
  path?: string,
): Promise<ProjectFileTree> {
  const query = path ? `?path=${encodeURIComponent(path)}` : ''
  return request(`/api/projects/${id}/files${query}`)
}

/**
 * One file's content (or a binary/truncation indicator) by its path from
 * that SAME project's tree above. An unsafe/unlisted/nonexistent path, or a
 * directory given where a file is expected, 404s.
 */
export function getProjectFilesContent(
  id: number,
  path: string,
): Promise<FileContentView> {
  return request(
    `/api/projects/${id}/files/content?path=${encodeURIComponent(path)}`,
  )
}

/**
 * Raw-bytes download URL for one file of the project's tree (mesa task 683) —
 * the file itself, not the capped/binary-blanked view above, which is why the
 * download can't be built client-side from `content`. Fetched (not used as an
 * `<a href>`) so a 404/422 renders in the pane instead of navigating the SPA
 * away to a JSON error page.
 */
export function projectFileDownloadUrl(id: number, path: string): string {
  return `/api/projects/${id}/files/download?path=${encodeURIComponent(path)}`
}

/**
 * Inline-image URL for one file of the project's tree (mesa task 801) — used
 * directly as an `<img src>`, never fetched as JSON, so no further encoding is
 * needed beyond the query escape here. The route serves only the allowlisted
 * image types (`isImagePath` in `fileImage.ts` mirrors that allowlist), with
 * `Content-Disposition: inline`, `nosniff` and a strict CSP; anything else it
 * refuses. Distinct from `projectFileDownloadUrl`, which is a save-to-disk
 * attachment fetched through `fetch` so its errors render in the pane.
 */
export function projectFileRawUrl(id: number, path: string): string {
  return `/api/projects/${id}/files/raw?path=${encodeURIComponent(path)}`
}

/**
 * Saves a file's full content, overwriting it on disk. Path and content ride
 * the JSON body (matches the request wrapper's Content-Type header, keeping
 * this mutating call inside the API's CSRF gate). A binary/truncated target,
 * or oversized new content, 422s; an unsafe/unlisted/nonexistent path 404s.
 * Returns the freshly re-read `FileContentView`.
 */
export function updateProjectFilesContent(
  id: number,
  path: string,
  content: string,
): Promise<FileContentView> {
  return request(
    `/api/projects/${id}/files/content`,
    jsonInit('PATCH', { path, content }),
  )
}

/**
 * Creates one EMPTY file at `path`, relative to the project's local_path
 * (mesa task 672). No content rides along — the file starts empty and is
 * filled in through `updateProjectFilesContent` above, which keeps a single
 * place where content is capped and binary-checked.
 *
 * A parent directory that doesn't resolve (traversal, absolute path, missing,
 * or itself a file) 404s; a final component that isn't a usable single file
 * name (empty, `.`/`..`, containing a separator) 422s; a name already taken on
 * disk — file, directory or dangling symlink — 409s. Returns the freshly read
 * `FileContentView` of the new file, so it can be opened without a second
 * request.
 */
export function createProjectFile(
  id: number,
  path: string,
): Promise<FileContentView> {
  return request(
    `/api/projects/${id}/files/content`,
    jsonInit('POST', { path }),
  )
}

/**
 * Creates an empty directory at `path` (naru task 2745). Same errors as
 * creating a file: 404 for a parent that doesn't resolve, 422 for a bad name
 * (or one the tree hides, like `node_modules`), 409 when the name is taken.
 * Returns the new `FileTreeEntry`.
 */
export function createProjectDir(
  id: number,
  path: string,
): Promise<FileTreeEntry> {
  return request(`/api/projects/${id}/files/dir`, jsonInit('POST', { path }))
}

/**
 * Moves one tree entry into the directory `dir` (tree-relative, `''` = the
 * project root), keeping its name (naru task 2745). Never overwrites or
 * merges: 409 when the name is taken there. 404 for a missing source or
 * destination, 422 for an illegal move (into itself, already in that folder,
 * the project root, across filesystems). Returns the entry at its new path.
 */
export function moveProjectFileEntry(
  id: number,
  path: string,
  dir: string,
): Promise<FileTreeEntry> {
  return request(
    `/api/projects/${id}/files/entry/move`,
    jsonInit('POST', { path, dir }),
  )
}

/**
 * Uploads one file into the directory `dir` (tree-relative, `''` = the project
 * root) as `name` (naru task 2732). The bytes ride the JSON body as standard
 * base64 with no data-URL prefix — the request wrapper's Content-Type keeps
 * this mutating call inside the API's CSRF gate.
 *
 * A file or symlink already called `name` 409s unless `overwrite` is set; a
 * folder with that name is never replaceable. A `name` that isn't a single
 * usable component, invalid base64, or content over the 25 MiB cap 422s (a
 * body far past the cap may come back as a bare non-JSON 413 instead, which is
 * why `fileUpload.ts` refuses an oversized file before encoding it); a `dir`
 * that doesn't resolve 404s. Returns the new `FileTreeEntry`.
 */
export function uploadProjectFile(
  id: number,
  dir: string,
  name: string,
  contentBase64: string,
  overwrite: boolean,
): Promise<FileTreeEntry> {
  return request(
    `/api/projects/${id}/files/upload`,
    jsonInit('POST', { dir, name, content_base64: contentBase64, overwrite }),
  )
}

/**
 * Renames one tree entry — file or directory — **within its own directory**
 * (mesa task 877). `name` is a single component, never a path: this moves
 * nothing between folders, which is what keeps the operation checkable against
 * the same `safe_path` chokepoint every other Files route goes through.
 *
 * An unsafe/unlisted/nonexistent `path` 404s; a `name` that isn't a usable
 * single component (empty, `.`/`..`, containing a separator), or a `path` naming
 * the project root itself, 422s; a name already taken on disk 409s. Returns the
 * renamed `FileTreeEntry`, whose `path` is what the open tabs are re-pointed at.
 */
export function renameProjectFileEntry(
  id: number,
  path: string,
  name: string,
): Promise<FileTreeEntry> {
  return request(
    `/api/projects/${id}/files/entry`,
    jsonInit('PATCH', { path, name }),
  )
}

/**
 * Deletes one tree entry (mesa task 877). A directory goes **recursively**,
 * with its whole contents — the same no-confirmation, no-`--force` posture the
 * rest of mesa takes, so the confirmation is the caller's job (the Files tree
 * raises an inline two-step prompt before it gets here).
 *
 * The path rides the query rather than a body, matching the other body-less
 * DELETEs; the JSON Content-Type still goes out, since the guard middleware
 * requires it on every mutating method. An unsafe/unlisted/nonexistent path
 * 404s; the project root itself 422s. Returns the destroyed `FileTreeEntry`,
 * which is what tells the tree whether a whole subtree of tabs just went away.
 */
export function deleteProjectFileEntry(
  id: number,
  path: string,
): Promise<FileTreeEntry> {
  return request(
    `/api/projects/${id}/files/entry?path=${encodeURIComponent(path)}`,
    jsonDelete(),
  )
}

/**
 * Every match of a literal `query` across the project's tree (mesa task 813) —
 * the Files tab's Cmd/Ctrl+Shift+F panel. Grouped by file, capped server-side
 * on every axis (matches per file, files, total, files opened), and searching
 * exactly the tree the browser lists: excluded and binary files are skipped
 * there, not filtered here.
 *
 * An empty query never reaches this (the panel refuses it) and would 422; a
 * query that simply matches nothing is a 200 with no files.
 */
export function searchProjectFiles(
  id: number,
  query: string,
  options: { caseSensitive: boolean; wholeWord: boolean },
): Promise<ProjectFileSearch> {
  const params = new URLSearchParams({ q: query })
  if (options.caseSensitive) params.set('case', 'true')
  if (options.wholeWord) params.set('word', 'true')
  return request(`/api/projects/${id}/files/search?${params.toString()}`)
}

/** Every file the project's tree could list, capped — the Files tab's
 *  Cmd/Ctrl+P box ranks this itself (`quickOpen.ts`, naru task 2744). */
export function listProjectFileNames(id: number): Promise<ProjectFileNames> {
  return request(`/api/projects/${id}/files/names`)
}

// ---- agents (live Claude Code sessions; local/LAN-page-gated endpoints) ----

/** Every live Claude Code session on the machine (no folder filter) — backs
 * the persistent Agents sidebar. */
export function listAllAgents(): Promise<AgentSession[]> {
  return request('/api/agents')
}

/** The Agent watcher's orbit: Naru, running jobs and their sub-agents, the queue (naru task 2541). */
export function getAgentOrbit(): Promise<AgentOrbit> {
  return request('/api/agents/orbit')
}

/** Stops a background session (`claude stop <id>`) — the other end of the
 * spawn. The conversation is kept (`claude attach <id>` resumes it); what
 * changes is that a stopped session leaves `claude agents --json`, so the
 * sidebar's next poll no longer lists it. */
export function stopAgent(id: string): Promise<{ id: string }> {
  return request(`/api/agents/${encodeURIComponent(id)}/stop`, jsonInit('POST', {}))
}

export function stopRun(id: string): Promise<unknown> {
  return request(`/api/runs/${encodeURIComponent(id)}/stop`, jsonInit('POST', {}))
}

/** One run and its last `tail` events (the server defaults to 500). The body
 * is the runner's untyped view: `{job, events}` — see `runEvents.ts`. */
export function getRun(id: string, tail?: number): Promise<RunShown> {
  const q = tail === undefined ? '' : `?tail=${tail}`
  return request(`/api/runs/${encodeURIComponent(id)}${q}`)
}

/** Queues a message for the run's claude (202); answers the job view. */
export function sendRunMessage(id: string, text: string): Promise<RunJob> {
  return request(`/api/runs/${encodeURIComponent(id)}/message`, jsonInit('POST', { text }))
}

/** Interrupts the turn in flight without ending the run; answers the job view. */
export function interruptRun(id: string): Promise<RunJob> {
  return request(`/api/runs/${encodeURIComponent(id)}/interrupt`, jsonInit('POST', {}))
}

// ---- workflows (mesa task 1607) ----
// The guard middleware requires a JSON Content-Type on every mutating method,
// so even body-less DELETEs send the header (src/api.rs Requirement 7).

function jsonDelete(): RequestInit {
  return { method: 'DELETE', headers: { 'Content-Type': 'application/json' } }
}

export function listWorkflows(project?: number): Promise<Workflow[]> {
  const qs = project !== undefined ? `?project=${project}` : ''
  return request(`/api/workflows${qs}`)
}

/** A workflow's whole graph in one object: the workflow, its nodes and edges. */
export function getWorkflow(id: number): Promise<WorkflowView> {
  return request(`/api/workflows/${id}`)
}

export interface WorkflowCreate {
  name: string
  project_id?: number
  description?: string
}

export function createWorkflow(body: WorkflowCreate): Promise<Workflow> {
  return request('/api/workflows', jsonInit('POST', body))
}

export interface WorkflowPatch {
  name?: string
  description?: string | null
  enabled?: boolean
  /** Replaces the whole struct-type list (naru task 1981). */
  types?: WorkflowType[]
}

export function updateWorkflow(id: number, patch: WorkflowPatch): Promise<Workflow> {
  return request(`/api/workflows/${id}`, jsonInit('PATCH', patch))
}

/** Copies a workflow (nodes and edges, not runs). The copy is created
 * disabled; the answer is its whole graph. */
export function duplicateWorkflow(id: number, name?: string): Promise<WorkflowView> {
  return request(`/api/workflows/${id}/duplicate`, jsonInit('POST', name === undefined ? {} : { name }))
}

/** Fetches a workflow's export file: its text and the filename the server proposed. */
export async function exportWorkflow(id: number): Promise<{ filename: string; text: string }> {
  const res = await fetch(`/api/workflows/${id}/export`)
  if (!res.ok) throw await apiErrorFrom(res)
  return {
    filename: downloadName(res.headers.get('Content-Disposition'), `workflow-${id}.naru-workflow.json`),
    text: await res.text(),
  }
}

/** Creates a disabled workflow from a parsed export file; the answer lists
 * the references this instance lacks. `projectId` binds it to a project. */
export function importWorkflow(
  document: Record<string, unknown>,
  projectId?: number,
): Promise<WorkflowImportResult> {
  return request(
    '/api/workflows/import',
    jsonInit('POST', projectId === undefined ? { document } : { document, project_id: projectId }),
  )
}

/** What "Install built-ins" answers: the built-ins created or updated, and
 * the names already up to date (naru task 2118). */
export interface BuiltinInstallResult {
  created: WorkflowView[]
  skipped: string[]
}

/** Installs any missing managed built-in workflow (a KB one left off) and
 * brings the others up to date; never switches one on or off. */
export function installBuiltinWorkflows(): Promise<BuiltinInstallResult> {
  return request('/api/workflows/builtins/install', jsonInit('POST', {}))
}

/** Returns the destroyed graph: the workflow plus its cascaded nodes and edges. */
export function deleteWorkflow(id: number): Promise<WorkflowView> {
  return request(`/api/workflows/${id}`, jsonDelete())
}

export interface WorkflowNodeCreate {
  kind: WorkflowNodeKind
  title: string
  config?: Record<string, unknown>
  x?: number
  y?: number
}

export function createWorkflowNode(
  workflowId: number,
  body: WorkflowNodeCreate,
): Promise<WorkflowNode> {
  return request(`/api/workflows/${workflowId}/nodes`, jsonInit('POST', body))
}

export interface WorkflowNodePatch {
  title?: string
  /** Replaces the whole config. */
  config?: Record<string, unknown>
  x?: number
  y?: number
}

export function updateWorkflowNode(
  id: number,
  patch: WorkflowNodePatch,
): Promise<WorkflowNode> {
  return request(`/api/workflow-nodes/${id}`, jsonInit('PATCH', patch))
}

/** Returns the destroyed node and the edges that cascaded with it. */
export function deleteWorkflowNode(
  id: number,
): Promise<{ node: WorkflowNode; edges: WorkflowEdge[] }> {
  return request(`/api/workflow-nodes/${id}`, jsonDelete())
}

export interface WorkflowEdgeCreate {
  from_node: number
  to_node: number
  /** Required on an edge leaving a branch (`true`/`false`) or decide (an
   *  option or `fallback`) node, refused on any other. */
  branch?: string
  /** The output / input pin the wire connects; absent = the default pin. */
  from_pin?: string
  to_pin?: string
  /** `data` for a pin-to-pin wire (both pins required); absent = `exec`. */
  kind?: WorkflowEdgeKind
}

export function createWorkflowEdge(
  workflowId: number,
  body: WorkflowEdgeCreate,
): Promise<WorkflowEdge> {
  return request(`/api/workflows/${workflowId}/edges`, jsonInit('POST', body))
}

export function deleteWorkflowEdge(id: number): Promise<WorkflowEdge> {
  return request(`/api/workflow-edges/${id}`, jsonDelete())
}

/** Runs the graph synchronously and answers the finished run. A *failed* run
 *  is still a 200 with `status: "failed"`; an `ApiError` means it could not run. */
export function runWorkflow(id: number, input?: string): Promise<WorkflowRun> {
  return request(
    `/api/workflows/${id}/run`,
    jsonInit('POST', input ? { input } : {}),
  )
}

/** A workflow's saved versions (naru task 2053), newest first, each with its
 * whole snapshot — the page diffs any two itself. */
export function listWorkflowRevisions(id: number): Promise<WorkflowRevision[]> {
  return request(`/api/workflows/${id}/revisions`)
}

/** Puts the workflow back to a revision (recorded as a new `restore of N` one). */
export function restoreWorkflowRevision(id: number, rev: number): Promise<WorkflowView> {
  return request(`/api/workflows/${id}/revisions/${rev}/restore`, jsonInit('POST', {}))
}

/** What a customised copy of a built-in is offered (naru task 2052). */
export function getWorkflowBuiltinUpdate(id: number): Promise<WorkflowBuiltinUpdate> {
  return request(`/api/workflows/${id}/builtin-update`)
}

/** Takes the new built-in graph or keeps the copy as it is. */
export function resolveWorkflowBuiltinUpdate(
  id: number,
  action: 'take' | 'keep',
): Promise<WorkflowView> {
  return request(`/api/workflows/${id}/builtin-update`, jsonInit('POST', { action }))
}

/** A workflow's runs, newest first, each with its steps. */
export function listWorkflowRuns(id: number): Promise<WorkflowRun[]> {
  return request(`/api/workflows/${id}/runs`)
}

export function getWorkflowRun(id: number): Promise<WorkflowRun> {
  return request(`/api/workflow-runs/${id}`)
}

/** A run's gate approvals (naru task 1993), newest first: all of them, or
 *  with `run` omitted only the pending ones of running runs. */
export function listWorkflowGates(run?: number): Promise<WorkflowGate[]> {
  return request(run === undefined ? '/api/workflow-gates' : `/api/workflow-gates?run=${run}&all=true`)
}

/** Approves or rejects a pending gate; an already-decided one is a 409 `ApiError`. */
export function decideWorkflowGate(id: number, decision: 'approved' | 'rejected'): Promise<WorkflowGate> {
  return request(`/api/workflow-gates/${id}/decide`, jsonInit('POST', { decision }))
}

/** Log lines, newest first; no `log` = every log, no `workflow` = every workflow. */
export function listWorkflowLog(
  log?: string,
  limit?: number,
  workflow?: number,
): Promise<WorkflowLogEntry[]> {
  const q = new URLSearchParams()
  if (log) q.set('log', log)
  if (workflow !== undefined) q.set('workflow', String(workflow))
  if (limit !== undefined) q.set('limit', String(limit))
  const qs = q.toString()
  return request(`/api/workflow-log${qs ? `?${qs}` : ''}`)
}

// ---- inbox (global update requests) ----

/** Inbox items, newest first. With `project`, only items assigned there. */
export function listInbox(project?: number): Promise<InboxItem[]> {
  const qs = project !== undefined ? `?project=${project}` : ''
  return request(`/api/inbox${qs}`)
}

export function getInboxItem(id: number): Promise<InboxItem> {
  return request(`/api/inbox/${id}`)
}

export interface InboxCreate {
  body: string
  /**
   * The task this item comes from (mesa task 847). Required: an item always
   * reports on a piece of work, and that task is what names the project and
   * the work on the reader's first line. An unknown id is a 422.
   */
  task_id: number
  author?: string
  /**
   * What the item is for (mesa task 846). Omitted, it is a `task-summary`:
   * the server decides, so a caller that says nothing never has an item
   * auto-triaged on its behalf.
   */
  kind?: InboxKind
}

export function createInboxItem(body: InboxCreate): Promise<InboxItem> {
  return request('/api/inbox', jsonInit('POST', body))
}

/**
 * Assign an item to a project: converts it into a todo task there and removes
 * it from the inbox. Resolves to the created task.
 */
export function assignInboxItem(id: number, projectId: number): Promise<Task> {
  return request(`/api/inbox/${id}`, jsonInit('PATCH', { project_id: projectId }))
}

/**
 * Mark an item read (mesa task 831), stamping `read_at` the first time. The
 * route is idempotent, so the page may send it without knowing whether it
 * already has; the resolved item carries the stamp.
 */
export function markInboxItemRead(id: number): Promise<InboxItem> {
  return request(`/api/inbox/${id}/read`, jsonInit('POST', {}))
}

/**
 * Archive an item, or put it back (mesa task 845). Unlike the read mark this
 * toggles, so the direction is the body; the resolved item carries the new
 * `archived_at`.
 */
export function setInboxItemArchived(
  id: number,
  archived: boolean,
): Promise<InboxItem> {
  return request(`/api/inbox/${id}/archive`, jsonInit('POST', { archived }))
}

/**
 * Spoken-audio URL for one inbox item (mesa task 815) — used directly as an
 * `<audio src>`, never fetched as JSON. The route synthesises the item's body
 * with `kokoro-rs` on the server and answers `audio/wav`; synthesis runs on
 * every request, so treat the URL as a play action rather than a cheap read.
 */
export function inboxSpeakUrl(id: number): string {
  return `/api/inbox/${id}/speak`
}

/**
 * Any of mesa's spoken-audio routes as a body the page reads itself (mesa task
 * 830) — the fallback for a browser whose media stack refuses the streamed
 * response. Apple's (iOS Safari, and Safari on a Mac) requires byte-range
 * support of an HTTP media source, and these routes are chunked with no
 * `Content-Length` on purpose, so `<audio src>` never gets past "the server is
 * not correctly configured" there. A `fetch` asks for none of that, and its
 * body arrives in pieces, so the audio can still start on the first sentence —
 * the decoding and the playing are `speechStream.ts`.
 *
 * Takes the URL rather than an item id (mesa task 855): the inbox and the live
 * page speak over two different routes, and which one is being read is the
 * caller's business, not this function's.
 *
 * A second full synthesis, so it is a fallback and never the first attempt:
 * the routes cache nothing. `signal` is what stop cancels it with — the render
 * already running on the server finishes regardless, as it does for a listener
 * that hangs up mid-stream.
 */
export async function fetchSpeech(
  url: string,
  signal: AbortSignal,
): Promise<ReadableStream<Uint8Array>> {
  const res = await fetch(url, { signal })
  if (!res.ok) throw await apiErrorFrom(res)
  if (res.body === null) throw new ApiError('http_error', 'no audio', 200)
  return res.body
}

/** Returns the destroyed item. */
export function deleteInboxItem(id: number): Promise<InboxItem> {
  return request(`/api/inbox/${id}`, jsonDelete())
}

// ---- live (the spoken conversation, mesa task 855) ----

/**
 * The Live page's one read: the current conversation, if any, and the turns
 * after `after`. The cursor is exclusive, so a poll that asks for what it has
 * already seen answers with an empty array — the transcript is accumulated by
 * the page (`liveTurns.ts`), not re-sent every two seconds.
 */
export function getLive(after?: number): Promise<LiveState> {
  const qs = after !== undefined ? `?after=${after}` : ''
  return request(`/api/live${qs}`)
}

/**
 * Starts a conversation and spawns the agent that drives it. At most one may
 * be live, so a second start while one is running is a 409 `conflict` naming
 * the session already there.
 */
export function startLive(projectId?: number, acceptOffer?: boolean): Promise<LiveSession> {
  return request(
    '/api/live',
    jsonInit('POST', {
      project_id: projectId ?? null,
      ...(acceptOffer ? { accept_offer: true } : {}),
    }),
  )
}

/**
 * A blank dark canvas board added to the live conversation (mesa task 1580) —
 * the whiteboard's "New board" button. `not_found` when nothing is live.
 */
export function createLiveBoard(): Promise<LiveBoard> {
  return request('/api/live/boards', jsonInit('POST', {}))
}

/**
 * One page of the global whiteboard history (naru task 1735): boards from
 * every session, newest first, plus every pinned board. `before` is the id
 * of the oldest board already loaded.
 */
export function getLiveBoardHistory(before?: number, limit = 10): Promise<LiveBoardHistoryPage> {
  const q = new URLSearchParams({ limit: String(limit) })
  if (before !== undefined) q.set('before', String(before))
  return request(`/api/live/boards?${q}`)
}

/** Pins or unpins a board of any session. */
export function pinLiveBoard(id: number, pinned: boolean): Promise<LiveBoardSummary> {
  return request(`/api/live/boards/${id}/pin`, jsonInit('POST', { pinned }))
}

/** Ends the conversation. Idempotent: ending an ended one returns it unchanged. */
export function stopLive(): Promise<LiveSession> {
  return request('/api/live', jsonDelete())
}

/** Restarts the agent of a live session whose agent has ended (naru task 2263). */
export function restartLiveAgent(): Promise<LiveSession> {
  return request('/api/live/restart', jsonInit('POST', {}))
}

/**
 * One dictated line from the person. Free text from a microphone by way of the
 * OS — untrusted data, which is why it goes into the store as a turn and
 * reaches the agent as one argument rather than anything a shell parses.
 * `ink` is the whiteboard the person drew on, flattened to a base64 PNG, and
 * the board it was drawn on (mesa task 1353) — sent only with new ink. `image`
 * is a picture the person **pasted** into the capture box (mesa task 1475),
 * mutually exclusive with `ink` — the server refuses both on one turn.
 */
export function sendLiveUtterance(
  text: string,
  ink?: { board_id: number; png_base64: string },
  view?: string | null,
  image?: { png_base64: string },
  client?: string,
): Promise<LiveTurn> {
  // `view` is the page's one-line view of the browser at submit (mesa task
  // 1424, `liveView.ts`); an absent or empty one stores none. `client` is this
  // browser's speaker id (naru task 2095): the server refuses the turn
  // `conflict` while another client holds the claim.
  const body: Record<string, unknown> = { text }
  if (ink !== undefined) body.ink = ink
  if (image !== undefined) body.image = image
  if (view) body.view = view
  if (client !== undefined) body.client = client
  return request('/api/live/utterance', jsonInit('POST', body))
}

/** A board's saved ink (mesa task 1582): the page's own JSON, or `null` when
 *  nothing was saved. */
export function getLiveBoardInkState(boardId: number): Promise<{ state: unknown }> {
  return request(`/api/live/boards/${boardId}/ink-state`)
}

/** Replaces a board's saved ink, last write wins (mesa task 1582). */
export function putLiveBoardInkState(
  boardId: number,
  state: Record<string, unknown>,
): Promise<{ updated_at: string }> {
  return request(`/api/live/boards/${boardId}/ink-state`, jsonInit('PUT', state))
}

/**
 * mesa's own report about the agent — blocked on a permission prompt, or
 * silent too long (mesa task 1157, `liveWatchdog.ts`) — recorded by the server
 * as a `mesa` turn so it is spoken once. Deduped server-side per working span:
 * the answer is the created turn or the existing one, and the page treats the
 * two alike.
 */
export function sendLiveNotice(kind: LiveNotice): Promise<LiveTurn> {
  return request('/api/live/notice', jsonInit('POST', { kind }))
}

/**
 * naru-audio's answer to "would this text wake the listener" (naru task 2622):
 * `POST /api/live/ambient/wake-check`, relayed, nothing stored. `match` and `word`
 * are null when it would not wake; `nearest` is the closest listed word either way.
 */
export interface WakeCheck {
  wake: boolean
  match: 'exact' | 'sound_alike' | null
  word: string | null
  distance: number | null
  reason: string
  nearest: { word: string; distance: number } | null
}

export function checkWake(text: string, wakeWords: string[]): Promise<WakeCheck> {
  return request('/api/live/ambient/wake-check', jsonInit('POST', { text, wake_words: wakeWords }))
}

/**
 * The input-direction mirror of the speak routes (mesa task 956): audio in,
 * text out, nothing retained on either side. `POST /api/live/transcribe`
 * hands the recording to the external `auris` binary and answers with
 * whatever it read back (`src/core/listen.rs`). The body carries the WAV as
 * base64 inside JSON rather than a raw `audio/wav` POST, so the route stays
 * inside the ordinary Content-Type gate with no carve-out for a second body
 * shape (`src/api.rs::TranscribeBody`).
 */
export function transcribeAudio(audioBase64: string): Promise<LiveTranscript> {
  return request('/api/live/transcribe', jsonInit('POST', { audio_base64: audioBase64 }))
}

/**
 * Cut the live agent's current turn (naru task 1889): `POST /api/live/interrupt`
 * answers `{interrupted, job|status}`; 404 `not_found` with no live session,
 * 503 `unavailable` for a legacy or absent agent. Callers fire it and forget it.
 */
export function interruptLive(): Promise<{ interrupted: boolean; job?: string; status?: string }> {
  return request('/api/live/interrupt', jsonInit('POST', {}))
}

/**
 * The whole answer of `GET /api/live/transcribe` (mesa task 1388): the
 * engine `audio.engine` names, its probe `state`, the sentence to show when
 * it is not ready and when the (cached) answer was taken. For the Settings
 * page's read-only probe line (mesa task 1391) and the live panel's engine
 * choice (mesa task 1390, which reads a failure as `legacy`). Errors
 * propagate, because a page showing the state must say it could not ask
 * rather than read that as "not ready". `fresh` (the live banner's Retry,
 * mesa task 1408) asks the server to re-probe instead of serving its cached
 * answer; everything else leaves it off.
 */
export function transcribeStatus(fresh = false): Promise<TranscribeStatus> {
  return request(fresh ? '/api/live/transcribe?fresh=1' : '/api/live/transcribe')
}

/**
 * The page reporting where the browser is, so the agent knows what the person
 * is looking at. Ambient, like the inbox's read mark: sent on arrival and on
 * every hash change, and a failure is forgotten rather than shown.
 *
 * Route and context travel together in one report (mesa task 888): they are
 * two halves of one answer — which page, and what is in focus on it — and a
 * page whose focus moved has not changed route, so splitting them would mean
 * two writes that can disagree. The window box (mesa task 895) is the third
 * member for the same reason: it says which desktop window all of that is
 * showing in, so the agent can photograph the page it is being told about.
 */
export function reportLiveRoute(
  route: string,
  context: LiveContext | null,
  window: LiveWindow | null,
  client: string,
  view: string | null,
  ambient?: boolean,
): Promise<LiveSession> {
  // `ambient` is the native host's verdict; a plain browser omits the key.
  const body =
    typeof ambient === 'boolean'
      ? { route, context, window, client, view, ambient }
      : { route, context, window, client, view }
  return request('/api/live/route', jsonInit('POST', body))
}

/**
 * Claims this browser as the conversation's speaker (mesa task 1267) — the
 * one client that says mesa's turns out loud.
 *
 * Only ever called from a deliberate press (Go live, Listen, unmute,
 * Resume). The report above carries the same id, but it is a *refresh*: it
 * keeps a claim this client already holds alive and can never take one, so a
 * background tab polling away never pulls the voice away from the browser
 * the person is talking to.
 */
export function claimLiveSpeaker(client: string): Promise<LiveSession> {
  return request('/api/live/speaker', jsonInit('POST', { client }))
}

/** The Ambient/Live switch for a page with no native host (naru task 2374):
 * writes the request the audio server obeys on its next check-in; 503
 * `unavailable` when no host is reporting. */
export function requestLiveAmbient(on: boolean): Promise<LiveSession> {
  return request('/api/live/ambient', jsonInit('POST', { on }))
}

/** What the audio server's ambient listener heard (naru task 2375):
 * naru-audio's in-memory `{events}` log, oldest first, relayed and never
 * stored. Parse with `ambientLog.ts`. */
export function getAmbientLog(): Promise<unknown> {
  return request('/api/live/ambient/log')
}

/** Releases the voice this client holds (naru task 2013, Detach): 204 whatever
 * it found; never ends the session. */
export async function leaveLiveSpeaker(client: string): Promise<void> {
  const res = await fetch('/api/live/leave', jsonInit('POST', { client }))
  if (!res.ok) throw await apiErrorFrom(res)
}

/**
 * Stamps a mesa turn as spoken, the first time. Idempotent and never moved —
 * the `read_at` rule — so a re-render can never make the page say a turn twice.
 */
export function markLiveTurnPlayed(id: number): Promise<LiveTurn> {
  return request(`/api/live/turns/${id}/played`, jsonInit('POST', {}))
}

/**
 * Spoken-audio URL for one live turn — used directly as an `<audio src>`, or
 * handed to `fetchSpeech` on the decode-it-yourself path. Synthesis runs on
 * every request, exactly as `inboxSpeakUrl`'s does, so it is a play action
 * rather than a cheap read; a turn with no text (a pure navigate) is a 422.
 */
export function liveSpeakUrl(id: number): string {
  return `/api/live/turns/${id}/speak`
}

// ---- CC Dashboard (Claude Code telemetry) ----

/** Model scorecard; blank bounds are omitted (mesa task 1514). */
export function getCcScorecard(since: string, until: string): Promise<CcScorecard> {
  return request(`/api/cc/scorecard${scorecardQuery(since, until)}`)
}

/** Claude Code telemetry for a window (`7d` | `30d` | `90d` | `all`). */
export function getCcDashboard(window: string): Promise<CcDashboard> {
  return request(`/api/cc?window=${encodeURIComponent(window)}`)
}

/**
 * Claude Code telemetry scoped to one project's sessions (cwd == local_path).
 * Same shape as getCcDashboard; never errors on an unmatched/unset local_path
 * (empty/zero dashboard instead) — only an unknown project id 404s.
 */
export function getProjectCcDashboard(
  projectId: number,
  window: string,
): Promise<CcDashboard> {
  return request(
    `/api/projects/${projectId}/cc?window=${encodeURIComponent(window)}`,
  )
}

/** Currently-running Claude Code sessions over the last `minutes`. */
export function getCcLive(minutes: number): Promise<CcLive> {
  return request(`/api/cc/live?minutes=${minutes}`)
}

/**
 * One session's call tree (nodes + edges). 404s for a session that was never
 * ingested — an empty graph is a real answer for a session that made no calls,
 * so the two are kept distinct.
 */
export function getCcSessionGraph(sessionId: string, limit?: number): Promise<CcSessionGraph> {
  const q = limit === undefined ? '' : `?limit=${limit}`
  return request(`/api/cc/sessions/${encodeURIComponent(sessionId)}/graph${q}`)
}

/**
 * The body behind one node of that call tree — a prompt's or response's prose,
 * or a tool call's / subagent spawn's full input. Read on demand, never part
 * of the graph payload: bodies are not stored in the db, so this one route
 * goes back to the transcript on disk. Hence a third failure mode beyond 404
 * (unknown node) and 422 (the `session` node has no text of its own): 503
 * `unavailable` when Claude Code has since deleted the transcript. `format`
 * says how to render `text` — `json` for tool/agent inputs, `text` for prose.
 */
export function getCcNodeText(sessionId: string, nodeId: string): Promise<CcNodeText> {
  return request(
    `/api/cc/sessions/${encodeURIComponent(sessionId)}/nodes/${encodeURIComponent(nodeId)}/text`,
  )
}

/**
 * One session's conversation — the Agent sidebar's chat view (task 814): its
 * main-thread prompts, replies and tool calls, oldest first, with full
 * uncapped bodies on the prose. Read straight off the transcript, so unlike
 * every other cc read it costs no ingest and answers for a session mesa
 * spawned moments ago; that is also why it is safe to poll. 503 `unavailable`
 * when the session has no transcript on disk.
 *
 * `text` on a prompt/response turn is **untrusted model-authored text**: it
 * may be rendered as markdown (structure only — `Markdown` never passes raw
 * HTML through) but never as HTML, and never as a URL.
 */
export function getCcSessionChat(sessionId: string, limit?: number): Promise<CcSessionChat> {
  const q = limit === undefined ? '' : `?limit=${limit}`
  return request(`/api/cc/sessions/${encodeURIComponent(sessionId)}/chat${q}`)
}

/**
 * One **subagent** of that session, read the same way — the Agents panel's
 * read-only child pane (mesa task 1278). Session-scoped: an `agentId`
 * belonging to another session does not resolve. Same `CcSessionChat` shape
 * as the session chat above, with `pending_question` always null — a subagent
 * has no chooser and no PTY to answer one through.
 */
export function getCcSubagentChat(
  sessionId: string,
  agentId: string,
  limit?: number,
): Promise<CcSessionChat> {
  const q = limit === undefined ? '' : `?limit=${limit}`
  return request(
    `/api/cc/sessions/${encodeURIComponent(sessionId)}/subagents/${encodeURIComponent(agentId)}/chat${q}`,
  )
}

/**
 * One session's aggregate detail — the default drill-down. Aggregated
 * server-side over every persisted row (the graph payload caps its nodes and
 * repeats one message's usage across siblings, so none of this is derivable
 * from it). 404s for a session that was never ingested.
 */
export function getCcSessionDetail(sessionId: string): Promise<CcSessionDetail> {
  return request(`/api/cc/sessions/${encodeURIComponent(sessionId)}`)
}

/**
 * Assigns one session (`agentId` null) or one of its subagent runs to a
 * project by hand, or with a null `projectId` removes that assignment (naru
 * task 2890). Answers the rows written or removed.
 */
export function putCcAssignment(
  sessionId: string,
  agentId: string | null,
  projectId: number | null,
): Promise<CcAssignment[]> {
  return request(
    '/api/cc/assignments',
    jsonInit('PUT', { session_id: sessionId, agent_id: agentId, project_id: projectId }),
  )
}

/** Live subscription usage (plan limits + reset times), fetched from Anthropic. */
export function getCcUsage(): Promise<CcUsage> {
  return request('/api/cc/usage')
}

/**
 * Relaunches the server on the current mesa binary on disk. The old process
 * exits shortly after responding, so the caller should poll for the server
 * coming back up (see `waitForServer` in Sidebar.tsx) before reloading.
 */
export function restartServer(): Promise<{ restarting: boolean }> {
  return request('/api/restart', jsonInit('POST', {}))
}

/** What one CC index reset re-ingested. Mirrors Rust's `CcSyncReport`, which
 * is CLI-facing and deliberately not a ts-rs export — hence hand-written here,
 * like `restartServer()`'s `{restarting}`. */
export type CcResetReport = {
  files_scanned: number
  files_ingested: number
  sessions: number
  messages_added: number
  tool_calls_added: number
}

/**
 * Deletes every stored `cc_*` row and re-reads the transcripts on disk — the
 * fix for costs recorded before the usage-dedupe fix, which a plain re-sync
 * cannot correct. Destructive: sessions whose transcript file is gone are lost
 * permanently. Takes ~10-30s on a real tree.
 */
export function resetCcIndex(): Promise<CcResetReport> {
  return request('/api/cc/reset', jsonInit('POST', {}))
}

/**
 * The four agent-spawn command templates in `~/.mesa/config.json`, each with
 * the built-in default it falls back to and the placeholders it may use
 * (docs/config.md). 502 `unavailable` means the file itself is unreadable or
 * malformed — a real state the Settings page shows rather than papering over.
 */
export function getConfig(): Promise<ConfigCommand[]> {
  return request('/api/config')
}

/**
 * Writes command templates and echoes the settings as re-read from disk, so
 * the caller never has to guess what landed. Only the keys passed are touched;
 * a blank value clears one back to its built-in default. 422 `validation` is a
 * template the spawn path would later reject (bad placeholder, unbalanced
 * quote) — nothing is written in that case.
 */
export function updateConfig(
  commands: Record<string, string>,
): Promise<ConfigCommand[]> {
  return request('/api/config', jsonInit('PUT', { commands }))
}

/**
 * The per-model-family price table the CC Dashboard estimates cost from: the
 * rates mesa ships, each with the `~/.mesa/config.json` override that beats it
 * (docs/config.md). `value: null` means the built-in `default` is in use; a
 * `default: null` row is a prefix the user added. 502 `unavailable` means the
 * config file itself is unreadable, exactly as for `getConfig`.
 */
export function getPricing(): Promise<ConfigPrice[]> {
  return request('/api/config/pricing')
}

/**
 * Writes price rows and echoes the table as re-read from disk. Only the
 * prefixes passed are touched; `null` removes one — restoring the built-in
 * rate for a family mesa ships, deleting the row for one you added. 422
 * `validation` is a bad prefix or a rate that isn't a finite number ≥ 0, and
 * nothing is written in that case.
 */
export function updatePricing(
  pricing: Record<string, ModelRates | null>,
): Promise<ConfigPrice[]> {
  return request('/api/config/pricing', jsonInit('PUT', { pricing }))
}

/**
 * The watcher settings in `~/.mesa/config.json`: today, how many queue-watcher
 * agents a project may run at once (mesa task 777). `queue_concurrency: null`
 * means the config says nothing, so the shipped `queue_concurrency_default`
 * applies. 502 `unavailable` means the config file itself is unreadable,
 * exactly as for `getConfig`.
 */
export function getWatchers(): Promise<ConfigWatchers> {
  return request('/api/config/watchers')
}

/**
 * Writes watcher settings and echoes them as re-read from disk. Only the keys
 * passed are touched; `null` removes one, restoring the built-in default. 422
 * `validation` is a value outside the accepted range or not a whole number,
 * and nothing is written in that case.
 */
export function updateWatchers(
  watchers: Record<string, number | null>,
): Promise<ConfigWatchers> {
  return request('/api/config/watchers', jsonInit('PUT', watchers))
}

/**
 * The `serve` section of `~/.mesa/config.json` (mesa task 1621): every `naru
 * serve` flag as a config key, each with its default, the value this run is
 * using and the command-line flag pinning it. `restart_required` is true when
 * the config now gives a different port, LAN switch or host list than this
 * process runs with. 502 `unavailable` as for `getConfig`.
 */
export function getServe(): Promise<ConfigServe> {
  return request('/api/config/serve')
}

/**
 * Writes `serve` settings and echoes them as re-read. Only the keys passed are
 * touched; `null` removes one, restoring its default. 422 `validation` writes
 * nothing.
 */
export function updateServe(
  serve: Record<string, number | boolean | string[] | null>,
): Promise<ConfigServe> {
  return request('/api/config/serve', jsonInit('PUT', serve))
}

/**
 * The global keyboard shortcuts in `~/.mesa/config.json` (mesa task 1079):
 * every action mesa binds, the chords the config overrides it with (`value`,
 * `null` when it says nothing) and the chords mesa ships (`default`). 502
 * `unavailable` means the config file itself is unreadable, exactly as for
 * `getConfig`.
 */
export function getKeymap(): Promise<ConfigKeymap> {
  return request('/api/config/keymap')
}

/**
 * Writes rebound shortcuts and echoes the keymap as re-read from disk. The
 * body is a flat map of action id to chords: only the actions passed are
 * touched, `null` removes one (restoring its built-in chords), and a list
 * replaces it. 422 `validation` is an action mesa doesn't bind, a malformed
 * chord, or a chord two actions would share — and nothing is written in that
 * case.
 */
export function updateKeymap(
  keymap: Record<string, string[] | null>,
): Promise<ConfigKeymap> {
  return request('/api/config/keymap', jsonInit('PUT', keymap))
}

/**
 * The speech settings in `~/.mesa/config.json`: the voice the inbox's play
 * button speaks in (mesa task 822), plus every voice the installed `kokoro-rs`
 * reports. `voice: null` means the config says nothing, so the synthesiser's
 * own default applies; an empty `voices` means mesa could not ask the binary,
 * not that there are none. 502 `unavailable` means the config file itself is
 * unreadable, exactly as for `getConfig`.
 */
export function getSpeech(model?: string): Promise<ConfigSpeech> {
  // `model` (mesa task 1425) asks for that text-to-speech model's voices
  // instead of the configured one's; blank is naru-audio's default model.
  return request(
    model === undefined
      ? '/api/config/speech'
      : `/api/config/speech?model=${encodeURIComponent(model)}`,
  )
}

/**
 * Writes speech settings and echoes them as re-read from disk. Only the keys
 * passed are touched; `null` removes one, restoring the synthesiser's default.
 * 422 `validation` is a name that isn't a voice (or isn't one this binary
 * offers), and nothing is written in that case.
 */
export function updateSpeech(
  speech: Record<string, string | number | null>,
): Promise<ConfigSpeech> {
  return request('/api/config/speech', jsonInit('PUT', speech))
}

/**
 * Adds a cloned voice to naru-audio (mesa task 1418): `name`, the clip as
 * base64 (WAV or MP3, ~5–15 s of one speaker), `text`, exactly what the clip
 * says, and `model` (mesa task 1455) — the text-to-speech model it is cloned
 * for, so a clone made while a model is drafted lands on that model rather
 * than naru-audio's own default. Base64 in JSON, like `transcribeAudio`, so
 * the route stays inside the Content-Type gate. 409 `conflict` is the legacy
 * engine or a taken name, 422 `validation` a name, model, clip or transcript
 * refused, 502 `unavailable` a daemon that did not answer — each carrying
 * the daemon's own message.
 */
export function addVoice(
  name: string,
  text: string,
  clipBase64: string,
  model?: string,
): Promise<AddedVoice> {
  return request(
    '/api/config/speech/voices',
    jsonInit('POST', { name, text, clip_base64: clipBase64, model: model || null }),
  )
}

/**
 * Exports the cloned voice `name` from naru-audio as one `naru-voice` file
 * (mesa task 1430): its clip byte for byte as base64 and its transcript.
 * Importing the file is `addVoice`. 409 `conflict` on the legacy engine, 404
 * `not_found` for no cloned voice of that name, 502 `unavailable` when
 * naru-audio does not answer.
 */
export function exportVoice(name: string): Promise<VoiceExport> {
  return request(`/api/config/speech/voices/${encodeURIComponent(name)}`)
}

/**
 * What the Settings page's **design a voice** panel needs for `model` (mesa
 * task 1426; `model` mesa task 1455, the drafted model, replacing a
 * hard-coded one): whether naru-audio has it pulled (always `false` on the
 * legacy engine, or when `model` is blank) and the two Naru texts it reads.
 */
export function getSpeechDesign(model: string): Promise<VoiceDesign> {
  return request(`/api/config/speech/design?model=${encodeURIComponent(model)}`)
}

/**
 * One take of a designed voice on `model` (mesa task 1426; `model` mesa task
 * 1455): the voice-design model reads Naru's short `sample` line or its
 * longer `reference` script — never caller text — in the voice
 * `instructions` describes, answered as one whole WAV. 409 `conflict` on the
 * legacy engine, 422 `validation` for a blank or over-long description or an
 * unfit model, 502 `unavailable` when naru-audio refuses.
 */
export async function designVoice(
  instructions: string,
  script: 'sample' | 'reference',
  model: string,
): Promise<Blob> {
  const res = await fetch(
    '/api/config/speech/design',
    jsonInit('POST', { instructions, script, model }),
  )
  if (!res.ok) throw await apiErrorFrom(res)
  return res.blob()
}

/**
 * The listen settings in `~/.mesa/config.json`: the model `live transcribe`
 * runs the external `auris` speech-to-text binary with (mesa task 955), plus
 * every model the installed `auris` reports. `model: null` means the config
 * says nothing, so `auris` picks its own default; an empty `models` means
 * mesa could not ask the binary, not that there are none. 502 `unavailable`
 * means the config file itself is unreadable, exactly as for `getConfig`.
 */
export function getListen(): Promise<ConfigListen> {
  return request('/api/config/listen')
}

/** The ambient wake words (naru tasks 1769, 2622); `["Naru"]` when never configured, `[]` when voice wake is off. */
export function getAmbient(): Promise<ConfigAmbient> {
  return request('/api/config/ambient')
}

/**
 * Replaces the wake words and echoes them as stored (trimmed, case-insensitive
 * duplicates dropped); `[]` is kept as "voice wake off". 422 `validation` is an entry with no letter
 * or digit, and nothing is written in that case.
 */
export function updateAmbient(wakeWords: string[]): Promise<ConfigAmbient> {
  return request('/api/config/ambient', jsonInit('PUT', { wake_words: wakeWords }))
}

/** The people voice library (naru task 2262, `docs/voice-enrollment.md`): naru-audio's, relayed. */
export function getVoicePeople(): Promise<VoicePeople> {
  return request('/api/voice/people')
}

export function addVoicePerson(name: string, owner?: boolean): Promise<VoicePerson> {
  return request('/api/voice/people', jsonInit('POST', { name, owner }))
}

/** `owner: true` makes the person "me" and clears it on everyone else. */
export function patchVoicePerson(
  id: number,
  patch: { name?: string; owner?: boolean },
): Promise<VoicePerson> {
  return request(`/api/voice/people/${id}`, jsonInit('PATCH', patch))
}

export function deleteVoicePerson(id: number): Promise<{ deleted: boolean }> {
  // The server's mutating-request gate wants a JSON Content-Type even with no body.
  return request(`/api/voice/people/${id}`, {
    method: 'DELETE',
    headers: { 'Content-Type': 'application/json' },
  })
}

/** Adds a recorded WAV (16 kHz mono, base64; 1 s or longer) to a person's clips. */
export function addVoiceClip(id: number, audioBase64: string): Promise<VoiceClip> {
  return request(`/api/voice/people/${id}/clips`, jsonInit('POST', { audio_base64: audioBase64 }))
}

export function deleteVoiceClip(id: number, clip: number): Promise<{ deleted: boolean }> {
  return request(`/api/voice/people/${id}/clips/${clip}`, {
    method: 'DELETE',
    headers: { 'Content-Type': 'application/json' },
  })
}

/**
 * This Naru instance's live voice guard switch and its id (naru task 2666):
 * Naru's own setting, sent to naru-audio on every live session.
 */
export function getVoiceGuard(): Promise<VoiceGuard> {
  return request('/api/voice/guard')
}

export function setVoiceGuard(live: boolean): Promise<VoiceGuard> {
  return request('/api/voice/guard', jsonInit('PUT', { live }))
}

/**
 * Copies a person from before instances onto this Naru: same name and "me"
 * flag, every clip that kept its audio. The original stays.
 */
export function copyVoicePerson(
  id: number,
): Promise<{ person: VoicePerson; copied: number; skipped: number }> {
  return request(`/api/voice/people/${id}/copy`, jsonInit('POST', {}))
}

/**
 * Writes listen settings and echoes them as re-read from disk. Only the keys
 * passed are touched; `null` removes one, restoring `auris`'s own default.
 * 422 `validation` is a name that isn't a model (or isn't one this binary
 * offers), and nothing is written in that case.
 */
export function updateListen(
  listen: Record<string, string | null>,
): Promise<ConfigListen> {
  return request('/api/config/listen', jsonInit('PUT', listen))
}

/**
 * The audio settings in `~/.mesa/config.json` (mesa task 1388): the naru-audio
 * daemon's URL, verbatim or `null` beside its built-in. 502 `unavailable` means
 * the config file itself is unreadable, exactly as for `getConfig`.
 */
export function getAudio(): Promise<ConfigAudio> {
  return request('/api/config/audio')
}

/**
 * Writes audio settings and echoes them as re-read from disk. Only the keys
 * passed are touched; `null` removes one, restoring the built-in. 422
 * `validation` is an unknown setting or a malformed URL, and nothing is
 * written in that case. A save drops the server's cached probe, so the next
 * `transcribeStatus()` asks the address just saved.
 */
export function updateAudio(
  audio: Record<string, string | null>,
): Promise<ConfigAudio> {
  return request('/api/config/audio', jsonInit('PUT', audio))
}

/**
 * One uncached health check of a daemon address without saving it (naru task
 * 1793). `null` checks the address in force. An unreachable daemon is a
 * normal answer (`state: 'daemon_down'`); a malformed URL is 422.
 */
export function testAudio(url: string | null): Promise<AudioTestResult> {
  return request('/api/config/audio/test', jsonInit('POST', { url }))
}

/** The saved colour theme (naru task 1784): `system`, a theme id, or `null`. */
export function getAppearance(): Promise<ConfigAppearance> {
  return request('/api/config/appearance')
}

/**
 * Saves the colour theme and echoes the section as re-read from disk. `null`
 * restores `system`; an unknown theme is 422 `validation`, nothing written.
 */
export function updateAppearance(theme: string | null): Promise<ConfigAppearance> {
  return request('/api/config/appearance', jsonInit('PUT', { theme }))
}

/**
 * Saves the live mark's skin alone (naru task 2121) — the body carries no
 * `theme`, so the saved theme is left as it is. An unknown id is 422.
 */
export function updateMarkSkin(skin: string): Promise<ConfigAppearance> {
  return request('/api/config/appearance', jsonInit('PUT', { mark_skin: skin }))
}

/**
 * Turns the expanded nav's corner mark on or off alone (naru task 2607) —
 * the body carries nothing else, so the theme and skin are left as they are.
 */
export function updateNavMark(on: boolean): Promise<ConfigAppearance> {
  return request('/api/config/appearance', jsonInit('PUT', { nav_mark: on }))
}

/** Every custom mark skin, oldest first, without bodies (naru task 2122). */
export function listMarkSkins(): Promise<MarkSkinSummary[]> {
  return request('/api/mark-skins')
}

/** One custom mark skin with its HTML body (the picker's Export). */
export function getMarkSkin(id: string): Promise<MarkSkinRecord> {
  return request(`/api/mark-skins/${encodeURIComponent(id)}`)
}

/** Stores a skin file; a taken name is 409, a bad name or a body over 64 KiB 422. */
export function createMarkSkin(body: { name: string; body: string }): Promise<MarkSkinRecord> {
  return request('/api/mark-skins', jsonInit('POST', body))
}

/** Deletes a custom skin; the server clears the saved choice if it was this one. */
export function deleteMarkSkin(id: string): Promise<MarkSkinRecord> {
  return request(`/api/mark-skins/${encodeURIComponent(id)}`, jsonDelete())
}

/** The URL a custom skin's sandboxed iframe loads. */
export function markSkinRenderUrl(id: string): string {
  return `/api/mark-skins/${encodeURIComponent(id)}/render`
}

/** Every theme, built-ins first (naru task 1843). */
export function listThemes(): Promise<Theme[]> {
  return request('/api/themes')
}

export function getTheme(id: string): Promise<Theme> {
  return request(`/api/themes/${encodeURIComponent(id)}`)
}

/** Copies a theme (built-in or custom) into a new custom one. */
export function createTheme(body: { from: string; name?: string }): Promise<Theme> {
  return request('/api/themes', jsonInit('POST', body))
}

/** Renames and/or changes any subset of the nine slots of a custom theme. */
export function updateTheme(
  id: string,
  patch: { name?: string; slots?: Partial<ThemeSlots> },
): Promise<Theme> {
  return request(`/api/themes/${encodeURIComponent(id)}`, jsonInit('PATCH', patch))
}

/** Deletes a custom theme; the server clears the saved setting if it was active. */
export function deleteTheme(id: string): Promise<Theme> {
  return request(`/api/themes/${encodeURIComponent(id)}`, jsonDelete())
}

/** Server-derived vars and contrast warnings for nine slots; writes nothing. */
export function previewTheme(slots: ThemeSlots): Promise<ThemePreview> {
  return request('/api/themes/preview', jsonInit('POST', { slots }))
}

/**
 * Spoken-sample URL for one voice (mesa task 824) — an `<audio src>` like
 * `inboxSpeakUrl`, never fetched as JSON. It speaks a fixed mesa sentence in
 * the voice named, reading nothing from the config file, which is what lets the
 * Settings page audition a **drafted** voice before saving it. A blank name is
 * the synthesiser's own default. Synthesis runs on every request, so this is a
 * play action, not a cheap read.
 */
export function speechPreviewUrl(voice: string, model = ''): string {
  // `model` is the drafted text-to-speech model (mesa task 1425); blank is
  // naru-audio's default, and the legacy engine ignores it.
  const query = `voice=${encodeURIComponent(voice)}&model=${encodeURIComponent(model)}`
  return `/api/config/speech/preview?${query}`
}

/**
 * Why a sample would not play: the server's own error message for the same
 * preview request (a refused voice or model, a daemon that is down), or `null`
 * when the server answered it fine — the failure was the browser's. An
 * `<audio>` element reports no reason, so this asks again; a good answer is
 * dropped unread rather than synthesised to the end.
 */
export async function speechPreviewError(
  voice: string,
  model = '',
): Promise<string | null> {
  const controller = new AbortController()
  try {
    const res = await fetch(speechPreviewUrl(voice, model), {
      headers: { Accept: 'application/json' },
      signal: controller.signal,
    })
    if (res.ok) return null
    return (await apiErrorFrom(res)).message
  } catch {
    return null
  } finally {
    controller.abort()
  }
}

/**
 * The live settings in `~/.mesa/config.json`: the instruction block a live
 * conversation's agent is spawned with (mesa task 867), plus the block mesa
 * ships. `prompt: null` means the config says nothing, so `default_prompt` is
 * what the agent gets. 502 `unavailable` means the config file itself is
 * unreadable, exactly as for `getConfig`.
 */
export function getLiveConfig(): Promise<ConfigLive> {
  return request('/api/config/live')
}

/**
 * Writes live settings and echoes them as re-read from disk. Only the keys
 * passed are touched; `null` removes one, restoring what mesa ships. 422
 * `validation` is a prompt past the length bound or an auto-send wait outside
 * its range, and nothing is written then.
 */
export function updateLiveConfig(
  live: Record<string, string | number | null>,
): Promise<ConfigLive> {
  return request('/api/config/live', jsonInit('PUT', live))
}

// ---- live memory: the notebook (mesa task 1147) ----

/**
 * The active notebook, oldest first — the bullets every live agent is spawned
 * holding (`docs/live.md`). Gated like Settings (`require_agent_access`):
 * this is text injected into a prompt.
 */
export function listLiveMemory(): Promise<LiveNotebookEntry[]> {
  return request('/api/live/memory')
}

/** Adds one entry. 422 `validation` names the entry length bound. Never
 *  refused for the word budget, which the dream pass keeps (mesa task 1337). */
export function addLiveMemory(body: string): Promise<LiveNotebookEntry> {
  return request('/api/live/memory', jsonInit('POST', { body }))
}

/** Rewrites one entry in place (same id, same provenance). 422 when the edit
 *  removes more than 30% of the notebook's words. */
export function updateLiveMemory(
  id: number,
  body: string,
): Promise<LiveNotebookEntry> {
  return request(`/api/live/memory/${id}`, jsonInit('PATCH', { body }))
}

/** Retires one entry — it stays in the searchable archive — and echoes it.
 *  The same 30%-removal guard as an edit. */
export function deleteLiveMemory(id: number): Promise<LiveNotebookEntry> {
  return request(`/api/live/memory/${id}`, jsonDelete())
}

// ---- scripts (user-authored shell) ----

/** The create/patch body. A `PATCH` sends only the keys it changes; `null` on
 * `project_id`/`description` clears that field, and `body` is sent verbatim —
 * it is shell source, so nothing on this path may rewrite it. */
export interface ScriptWrite {
  project_id?: number | null
  name?: string
  description?: string | null
  body?: string
  args?: ScriptArg[]
}

/** Every script, or just one project's. Ordered by name, server-side. */
export function listScripts(project?: number): Promise<Script[]> {
  const qs = project !== undefined ? `?project=${project}` : ''
  return request(`/api/scripts${qs}`)
}

export function getScript(id: number): Promise<Script> {
  return request(`/api/scripts/${id}`)
}

/**
 * Authoring a script is authoring a program mesa will execute, so all three
 * mutations sit behind the server's `require_agent_access` gate — the same one
 * the reads and the run beside them carry (mesa task 1022, docs/scripts.md):
 * strictly local in default mode, and under `--lan` served to a page this
 * server handed out. A 403 here is a rebound or cross-site page, not a bug.
 * A duplicate name is 409 `conflict`.
 */
export function createScript(body: ScriptWrite): Promise<Script> {
  return request('/api/scripts', jsonInit('POST', body))
}

export function updateScript(id: number, body: ScriptWrite): Promise<Script> {
  return request(`/api/scripts/${id}`, jsonInit('PATCH', body))
}

/** Sets (or, with null, removes) an agent's frontmatter `model:` in the stored
 * body and the on-disk agent file together (naru task 1911). */
export function setLibraryModel(id: number, model: string | null): Promise<LibraryItem> {
  return request(`/api/library/${id}/model`, jsonInit('PUT', { model }))
}

/** Returns the destroyed record — the recoverable delete echo. */
export function deleteScript(id: number): Promise<Script> {
  return request(`/api/scripts/${id}`, jsonDelete())
}

/**
 * Runs the script with `values` (declared arguments only; a blank one is
 * omitted so its default fills in — see `scriptDraft.ts::valuesFor`). Resolves
 * for a **failing** script too: a nonzero `exit_code` is the script's own
 * result, carried in the record, not a rejected promise. Rejects only for a
 * validation error, a missing script, or bash failing to spawn (502
 * `unavailable`). Runs are not persisted.
 */
/**
 * Runs a script and hands each `ScriptRunEvent` to `onEvent` as its NDJSON
 * line arrives (mesa task 1196). Resolves when the body ends; a refusal
 * before the stream starts (422, 403, 502…) rejects with the usual
 * `ApiError`. Aborting `signal` is the Stop button: the server kills the
 * script when the response is dropped. `fetch` + a body reader rather than
 * `EventSource`, which cannot POST.
 */
export async function runScriptStream(
  id: number,
  values: Record<string, string>,
  onEvent: (event: ScriptRunEvent) => void,
  signal: AbortSignal,
): Promise<void> {
  const res = await fetch(`/api/scripts/${id}/run/stream`, {
    ...jsonInit('POST', { values }),
    headers: { 'Content-Type': 'application/json', Accept: 'application/x-ndjson' },
    signal,
  })
  if (!res.ok) throw await apiErrorFrom(res)
  await readNdjson(res, onEvent)
}

/**
 * Reads an `application/x-ndjson` body to its end, handing each line that
 * parses to `onEvent`. Both script-run streams share it — the POST that owns
 * its run and the GET that only watches one — so a replayed byte and a live
 * one can never be cut or parsed differently.
 */
async function readNdjson<T = ScriptRunEvent>(
  res: Response,
  onEvent: (event: T) => void,
  parse: (line: string) => T | null = parseEvent as (line: string) => T | null,
): Promise<void> {
  if (res.body === null) return
  const reader = res.body.getReader()
  const decoder = new TextDecoder()
  let rest = ''
  const deliver = (lines: string[]) => {
    for (const line of lines) {
      const event = parse(line)
      if (event !== null) onEvent(event)
    }
  }
  for (;;) {
    const { done, value } = await reader.read()
    if (done) break
    const cut = splitNdjson(rest, decoder.decode(value, { stream: true }))
    rest = cut.rest
    deliver(cut.lines)
  }
  deliver(finishNdjson(rest + decoder.decode()))
}

/**
 * Follows the Files tab's directory watch (naru task 1873): one NDJSON line
 * per `FilesWatchEvent` until the body ends. Resolves when the stream ends;
 * the caller re-opens it after `reconnectDelayMs`. Aborting `signal` closes it.
 */
export async function watchProjectFiles(
  projectId: number,
  onEvent: (event: FilesWatchEvent) => void,
  signal: AbortSignal,
): Promise<void> {
  const res = await fetch(`/api/projects/${projectId}/files/watch`, {
    headers: { Accept: 'application/x-ndjson' },
    signal,
  })
  if (!res.ok) throw await apiErrorFrom(res)
  await readNdjson(res, onEvent, parseWatchLine)
}

// ---- detached script runs (mesa task 1224) ----
//
// The third run shape, and the only one with a row behind it. The two above
// are request-scoped — nothing is stored and hanging up is the stop; a
// detached run belongs to the *server*, outlives the tab that started it, and
// ends only at its own exit or an explicit stop. That is what lets the page
// reopen a run by its id, live or long finished.

/**
 * Starts the script detached and resolves with its run row at once, before a
 * line of output exists. `values` is the same declared-arguments map the
 * other two run routes take (`scriptDraft.ts::valuesFor`), and the same
 * failures reject before any row is written: 422 for bad values or an
 * unusable cwd, 404 for an unknown script, 502 when bash will not start.
 */
export function startScriptRun(
  id: number,
  values: Record<string, string>,
): Promise<ScriptRunRecord> {
  return request(`/api/scripts/${id}/run/detach`, jsonInit('POST', { values }))
}

/** Stored runs, newest first: one script's, or every script's. */
export function listScriptRuns(script?: number, limit?: number): Promise<ScriptRunRecord[]> {
  const params = new URLSearchParams()
  if (script !== undefined) params.set('script', String(script))
  if (limit !== undefined) params.set('limit', String(limit))
  const qs = params.toString()
  return request(`/api/script-runs${qs ? `?${qs}` : ''}`)
}

/** One run's row — what the form, the clock and the state are restored from. */
export function getScriptRun(runId: number): Promise<ScriptRunRecord> {
  return request(`/api/script-runs/${runId}`)
}

/**
 * Replays what the run has printed and then follows it, the same NDJSON
 * `runScriptStream` reads. Resolves when the body ends, which for a live run
 * is when the run itself ends and for a finished one is at once.
 *
 * Aborting `signal` is **not** a stop — unlike `runScriptStream`, dropping
 * this connection leaves the run going. `stopScriptRun` is the only stop.
 */
export async function streamScriptRun(
  runId: number,
  onEvent: (event: ScriptRunEvent) => void,
  signal: AbortSignal,
): Promise<void> {
  const res = await fetch(`/api/script-runs/${runId}/stream`, {
    headers: { Accept: 'application/x-ndjson' },
    signal,
  })
  if (!res.ok) throw await apiErrorFrom(res)
  await readNdjson(res, onEvent)
}

/**
 * Stops a detached run. Idempotent: stopping one that is already over is a
 * 200 carrying the record, not an error. The record comes back as the row
 * stands *now*, so a run stopped this instant still reads `running` — the
 * terminal status arrives on the open stream or the next poll.
 */
export function stopScriptRun(runId: number): Promise<ScriptRunRecord> {
  return request(`/api/script-runs/${runId}/stop`, jsonInit('POST', {}))
}

// ---- Artifacts (mesa task 974) ----
//
// `Artifact` here is an unrelated record type from `Task.artifact` — the
// existing bounded pointer string (a SHA/PR URL/path) a task carries at
// close-out (docs/artifacts.md). All six routes below sit behind the plain
// `guard` middleware only, unconditionally, in both serve modes — the
// sandbox on the render route is the whole defense, so its behaviour must
// not depend on which mode `serve` is running in (docs/artifacts.md).

/** The create body. `project_id` is fixed at creation and never sent again —
 * see `artifactDraft.ts`'s module note. */
export interface ArtifactCreate {
  project_id: number
  task_id: number | null
  name: string
  content_type: string
  body: string
}

/** The patch body. There is no `project_id` here: it is immutable after
 * creation. */
export interface ArtifactPatch {
  task_id?: number | null
  name?: string
  content_type?: string
  body?: string
}

/** Every artifact in one project, without its `body` — the `TaskSummary`
 * posture: a project's artifact bodies are capped at 2 MiB each, so a list
 * of them would otherwise push tens of megabytes into the browser for
 * nothing the list view reads. Fetch the full record with `getArtifact` for
 * whichever one is actually selected. Ordered by name, server-side. */
export function listArtifacts(projectId: number): Promise<ArtifactSummary[]> {
  return request(`/api/projects/${projectId}/artifacts`)
}

export function createArtifact(
  projectId: number,
  body: ArtifactCreate,
): Promise<Artifact> {
  return request(`/api/projects/${projectId}/artifacts`, jsonInit('POST', body))
}

export function getArtifact(id: number): Promise<Artifact> {
  return request(`/api/artifacts/${id}`)
}

export function updateArtifact(id: number, body: ArtifactPatch): Promise<Artifact> {
  return request(`/api/artifacts/${id}`, jsonInit('PATCH', body))
}

/** Returns the destroyed record — the recoverable delete echo. */
export function deleteArtifact(id: number): Promise<Artifact> {
  return request(`/api/artifacts/${id}`, jsonDelete())
}

/** The URL an artifact's rendered body lives at (spec §4): a raw response
 * carrying its own Content-Type/CSP, framed with
 * `sandbox="allow-scripts"` and no `allow-same-origin` — never fetched with
 * `request()`, since it is not JSON. */
export function artifactRenderUrl(projectId: number, artifactId: number): string {
  return `/api/projects/${projectId}/artifacts/${artifactId}/render`
}

/** Where one live board's body is served from (mesa task 1071): an
 * `<iframe src>`, an `<img src>` or a plain `fetch` for the markdown kind —
 * never `request()`, since it is not JSON. The route carries its own
 * Content-Type and, for the two document kinds, the byte-identical CSP
 * `artifactRenderUrl` above is rendered under; framing it is what makes an
 * agent-written document safe to look at. */
export function liveBoardRenderUrl(id: number): string {
  return `/api/live/boards/${id}/render`
}

/**
 * A past live session's whole whiteboard history (mesa task 1448) — every
 * board it ever pushed, oldest first, each with the ink drawn on it. 404s
 * for an unknown session id; a session that never pushed a board answers
 * with an empty array.
 */
export function getLiveSessionBoardHistory(sessionId: number): Promise<LiveBoardHistoryEntry[]> {
  return request(`/api/live/sessions/${sessionId}/boards`)
}

/** Where one turn's annotated whiteboard PNG is served from (mesa task
 * 1448) — an `<img src>`, never `request()`, since it is not JSON. 404s for
 * a turn with no ink or ink the 30-day purge has already removed. */
export function liveTurnInkUrl(turnId: number): string {
  return `/api/live/turns/${turnId}/ink`
}

// ---- Library (mesa task 919) ----

export interface LibraryCreate {
  kind: LibraryKind
  scope: LibraryScope
  project_id: number | null
  name: string
  body: string
  /** A prompt's "also a slash command" flag (mesa task 1139); the server
   * refuses it on any other kind. */
  export_command?: boolean
}

export interface LibraryPatch {
  name?: string
  body?: string
  export_command?: boolean
  /** A skill's sibling files (mesa task 1605): absent leaves them alone, a
   * map replaces the whole set. */
  files?: Record<string, string>
}

/** Every library item — the db rows plus every built-in not shadowed by one
 * (`id: null`, `builtin: true`). Unscoped when `project` is omitted. Every
 * call below — reads as much as mutations — sits behind the server's
 * `require_agent_access` gate (mesa task 1004, docs/library.md): strictly
 * loopback in default mode, and under `--lan` served to a page this server
 * handed out, so the Library page works from a phone exactly as the Terminal
 * and Agents pages already do. */
export function listLibrary(project?: number): Promise<LibraryItem[]> {
  const qs = project !== undefined ? `?project=${project}` : ''
  return request(`/api/library${qs}`)
}

export function getLibraryItem(id: number): Promise<LibraryItem> {
  return request(`/api/library/${id}`)
}

export function createLibraryItem(body: LibraryCreate): Promise<LibraryItem> {
  return request('/api/library', jsonInit('POST', body))
}

export function updateLibraryItem(id: number, body: LibraryPatch): Promise<LibraryItem> {
  return request(`/api/library/${id}`, jsonInit('PATCH', body))
}

/** Returns the destroyed record — the recoverable delete echo. Deleting an
 * unshadowed built-in (no db row to destroy) is `validation`. */
export function deleteLibraryItem(id: number): Promise<LibraryItem> {
  return request(`/api/library/${id}`, jsonDelete())
}

/** A stored item's history, most distinct body per entry (a save that leaves
 * the body byte-identical writes no new version). */
export function listLibraryVersions(id: number): Promise<LibraryVersion[]> {
  return request(`/api/library/${id}/versions`)
}

/** Editing a built-in forks it: this creates the db row carrying
 * `builtin_id`, rather than PATCHing something that does not exist yet. */
export function forkLibraryItem(
  builtinId: string,
  body: string,
  exportCommand = false,
): Promise<LibraryItem> {
  return request(
    `/api/library/builtins/${builtinId}/fork`,
    jsonInit('POST', { body, export_command: exportCommand }),
  )
}

/** How a fork answers a built-in that changed under it (mesa task 1349). */
export type LibraryBuiltinAction = 'keep' | 'take' | 'merge'

/** Records the decision on a fork flagged `builtin_updated`: `keep` leaves
 * its body alone, `take` replaces it with the current built-in body, `merge`
 * replaces it with `body` (required there, refused on the other two). Every
 * action clears the flag; the answer is the updated item. */
export function resolveLibraryBuiltin(
  id: number,
  action: LibraryBuiltinAction,
  body?: string,
): Promise<LibraryItem> {
  return request(
    `/api/library/${id}/builtin`,
    jsonInit('POST', body === undefined ? { action } : { action, body }),
  )
}

/** The sync scan: one row per path, comparing the stored body, the file on
 * disk and the last-agreed baseline. Unscoped when `project` is omitted. */
export function getLibrarySync(project?: number): Promise<LibrarySyncRow[]> {
  const qs = project !== undefined ? `?project=${project}` : ''
  return request(`/api/library/sync${qs}`)
}

/** Applies a batch of resolutions. Per-row, not all-or-nothing: a failing row
 * is reported in its own result and the rest still apply. */
export function applyLibrarySync(
  projectId: number | null,
  resolutions: { path: string; choice: 'mesa' | 'disk' | 'skip' }[],
): Promise<LibrarySyncResult[]> {
  return request(
    '/api/library/sync',
    jsonInit('POST', { project_id: projectId, resolutions }),
  )
}

/** The whole library as a portable bundle (mesa task 963) — db rows only, no
 * unshadowed built-in. Always unscoped: the Library page has no
 * project-scope concept (`listLibrary()` above is called the same way). */
export function exportLibrary(): Promise<LibraryBundle> {
  return request('/api/library/export')
}

/** What importing this bundle would meet here, item by item (mesa task
 * 1292) — computed server-side because the rule matching an item to an
 * existing row is import's own, and a preview that matched differently would
 * preview a different import. Writes nothing. */
export function previewLibraryImport(bundle: LibraryBundle): Promise<LibraryImportRow[]> {
  return request('/api/library/import/preview', jsonInit('POST', { bundle }))
}

/** Imports a bundle. Per-item, not all-or-nothing — a failing item is
 * reported in its own result and the rest still apply. `resolutions` decides
 * one item each, by identity; an item none of them names falls back to
 * `onConflict`. */
export function importLibrary(
  bundle: LibraryBundle,
  onConflict: 'skip' | 'replace',
  resolutions: ImportResolution[] = [],
): Promise<LibraryImportResult[]> {
  return request(
    '/api/library/import',
    jsonInit('POST', { bundle, on_conflict: onConflict, resolutions }),
  )
}

/** Where one `hook` item stands in its scope's `.claude/settings.json`, and
 * what mesa would write to register it (mesa task 1115). A stored row is
 * addressed by id, an unshadowed built-in by its builtin id (`HookRef`). */
export function getLibraryHook(ref: HookRef): Promise<LibraryHookStatus> {
  return request(hookPath(ref))
}

/** Registers this hook under one event — or, with `event` omitted, under
 * every registration its header declares (naru task 2704). Idempotent, and
 * answers the same status object the read does — so the page renders the
 * file's new state rather than assuming the write landed. An omitted
 * `matcher` lets the server apply its own default (`*`, every tool). */
export function registerLibraryHook(
  ref: HookRef,
  event?: string,
  matcher?: string,
): Promise<LibraryHookStatus> {
  return request(hookPath(ref), jsonInit('POST', { event, matcher }))
}

/** Hook commands in one scope's `.claude/settings.json` whose script lives
 * outside `.claude/hooks/` (mesa task 1128) — a pure read; nothing moves
 * until `adoptLibraryHook`. `projectId` is required at project scope and
 * refused at user scope, the CLI's own pair. */
export function listOrphanHooks(
  scope: LibraryScope,
  projectId: number | null,
): Promise<LibraryOrphanHook[]> {
  const q = projectId === null ? `scope=${scope}` : `scope=${scope}&project=${projectId}`
  return request(`/api/library/hooks/orphans?${q}`)
}

/** Moves one such script into `.claude/hooks/`, rewrites the command(s)
 * naming it and creates the library row. Answers the new row's hook status,
 * so the page renders what landed. */
export function adoptLibraryHook(
  scope: LibraryScope,
  projectId: number | null,
  path: string,
): Promise<LibraryHookStatus> {
  return request(
    '/api/library/hooks/adopt',
    jsonInit('POST', { scope, project_id: projectId, path }),
  )
}

/** Removes this hook's registrations — all of them, or only those the query
 * narrows to. The narrowing rides in the query string, not a body: mesa has
 * no DELETE-with-body route anywhere. Same status object back. */
export function unregisterLibraryHook(
  ref: HookRef,
  event?: string,
  matcher?: string,
): Promise<LibraryHookStatus> {
  return request(`${hookPath(ref)}${unregisterHookQuery(event, matcher)}`, jsonDelete())
}

// ---- knowledge base (naru task 1928) ----

/** One note's markdown body and source sessions, as `naru kb show`. */
export function getKbNote(
  path: string,
): Promise<{ path: string; body: string; sessions: string[] }> {
  return request(`/api/kb/note?path=${encodeURIComponent(path)}`)
}

/** Every note's metadata, as `naru kb list`. */
export function listKbNotes(): Promise<KbNoteInfo[]> {
  return request('/api/kb/notes')
}

/** The automatic lookup's counts over the last 28 days, as `naru kb usage`. */
export function getKbUsage(): Promise<KbUsage> {
  return request('/api/kb/usage')
}

/** Near-duplicate clusters, biggest first, as `naru kb dupes`. */
export function getKbDupes(): Promise<
  { score: number; notes: { path: string; title: string; tags: string[] }[] }[]
> {
  return request('/api/kb/dupes')
}

/** `naru kb merge <keep> <drop>...`: folds the drops into `keep`, deletes them. */
export function mergeKbNotes(
  keep: string,
  drop: string[],
): Promise<{ kept: string; removed: string[] }> {
  return request('/api/kb/merge', jsonInit('POST', { keep, drop }))
}

/** `naru kb ask`: one model call; empty `answer` = the notes don't say. */
export function askKb(
  question: string,
): Promise<{ answer: string; sources: { path: string; title: string }[] }> {
  return request('/api/kb/ask', jsonInit('POST', { question }))
}

// --- Plugins (naru task 3024, docs/plugins.md) -------------------------------

/** Every discovered plugin with its approval state and live status. */
export function listPlugins(): Promise<PluginStatus[]> {
  return request('/api/plugins')
}

/** One `ui.call` from a plugin's frame. The plugin id is the caller's, never
 *  read from the frame's message. A down plugin is an `unavailable` error. */
export function pluginRpc(
  id: string,
  method: string,
  params: unknown,
  surface: 'page' | 'panel' | 'embed',
): Promise<{ result: unknown }> {
  return request(`/api/plugins/${encodeURIComponent(id)}/rpc`, jsonInit('POST', { method, params, surface }))
}

/** Allow: stores the manifest's permissions as approved (agent-grade). */
export function approvePlugin(id: string): Promise<PluginStatus> {
  return request(`/api/plugins/${encodeURIComponent(id)}/approve`, jsonInit('POST', {}))
}

/** Restart now, resetting the backoff and the give-up (agent-grade). */
export function restartPlugin(id: string): Promise<{ restarting: string }> {
  return request(`/api/plugins/${encodeURIComponent(id)}/restart`, jsonInit('POST', {}))
}

/** The tail of the plugin's log (agent-grade). */
export function getPluginLog(id: string, tail = 200): Promise<{ id: string; log: string }> {
  return request(`/api/plugins/${encodeURIComponent(id)}/log?tail=${tail}`)
}
