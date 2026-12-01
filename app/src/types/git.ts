import type { UpdateState } from './updates'

export type OperationId =
  | 'fetch'
  | 'pull'
  | 'push'
  | 'commit'
  | 'branch'
  | 'switch'
  | 'merge'
  | 'rebase'
  | 'cherry-pick'
  | 'stash'
  | 'stash-pop'
  | 'reset-soft'
  | 'reset-hard'
  | 'revert'
  | 'recovery'
  | 'reflog'

export type RiskLevel = 'safe' | 'caution' | 'danger'
export type ViewId = 'workspace' | 'operations' | 'recipes' | 'diagnostics' | 'recovery'

export interface OperationDefinition {
  id: OperationId
  label: string
  english: string
  command: string
  category: '同步' | '提交' | '分支' | '整合' | '恢复'
  summary: string
  mechanism: string
  result: string
  risk: RiskLevel
  color: string
  affects: string[]
}

export interface PlanStep {
  id: string
  operation: OperationId
  title: string
  command: string
  explanation: string
  params?: Record<string, string | boolean | number>
}

export interface Recipe {
  id: string
  title: string
  need: string
  description: string
  risk: RiskLevel
  recommended: boolean
  context: string
  steps: PlanStep[]
  outcome: string
  rollback: string
}

export interface CommitNode {
  hash: string
  shortHash: string
  message: string
  author: string
  date: string
  parents: string[]
  refs: string[]
  lane: number
  color: string
  ghost?: boolean
}

export interface ChangedFile {
  path: string
  originalPath?: string
  index: string
  workingDir: string
  dirtySubmodule?: boolean
}

export interface BranchInfo {
  name: string
  current: boolean
  remote: boolean
  upstream?: Upstream
}

export interface Upstream {
  remote: string
  ref: string
  head: string
}

export interface Checkout {
  head: string
  currentBranch: string
  detached: boolean
  upstream?: Upstream
}

export interface RepoSnapshot extends Checkout {
  name: string
  path: string
  tracking: string
  ahead: number
  behind: number
  defaultRemote: string
  defaultBranch: string
  commits: CommitNode[]
  files: ChangedFile[]
  branches: BranchInfo[]
  remotes: Array<{ name: string; url: string }>
  operationInProgress: 'merge' | 'rebase' | 'cherry-pick' | 'revert' | 'am' | null
  hasConflicts?: boolean
  isDemo?: boolean
}

export interface RecoveryRecord {
  id: string
  repoPath: string
  title: string
  createdAt: string
  preHead: string
  branch?: string
  backupRef?: string
  stashRef?: string
  stashHash?: string
  protectedChanges?: string[]
  rollbackRef?: string
  conflictRef?: string
  rollbackRefs?: Array<{ ref: string; backup: string }>
  after?: Checkout
  status: 'ready' | 'completed' | 'failed' | 'remote' | 'recorded' | 'running' | 'rollback-failed'
  commands: string[]
  summary: string
}

export interface Diagnosis {
  code: string
  title: string
  summary: string
  causes: string[]
  evidence: string
  suggestions: Array<{
    label: string
    detail: string
    recipeId?: string
    operation?: OperationId
  }>
}

export interface GitExecutionResult {
  ok: boolean
  message: string
  snapshot?: RepoSnapshot
  recovery?: RecoveryRecord
  diagnosis?: Diagnosis
  logs?: string[]
  warning?: string
  entries?: ReflogEntry[]
}

export interface ReflogEntry {
  hash: string
  shortHash: string
  selector: string
  summary: string
}

export interface DiffFile {
  path: string
  originalPath?: string
  status: string
  added: number | null
  removed: number | null
}

export type DiffRequest = { kind: 'commit-files'; hash: string } | { kind: 'commit'; hash: string; path?: string; originalPath?: string; expanded?: boolean } | { kind: 'staged' | 'worktree'; path: string; expanded?: boolean }
export interface DiffResult extends GitExecutionResult {
  files?: DiffFile[]
  text?: string
  truncated?: boolean
}

export interface RecentRepository { name: string; path: string }

export interface CloneRequest {
  url: string
  destination: string
  username?: string
  token?: string
  saveToken?: boolean
}

export interface CredentialRequest {
  remote: string
  username: string
  token: string
  saveToken: boolean
}

export interface LoomGitBridge {
  isDesktop: true
  chooseDirectory: () => Promise<string | null>
  cloneRepository: (request: CloneRequest) => Promise<GitExecutionResult>
  openRepository: (path: string) => Promise<GitExecutionResult>
  listRecent: () => Promise<RecentRepository[] | GitExecutionResult>
  updateCredential: (path: string, request: CredentialRequest) => Promise<GitExecutionResult>
  refresh: (path: string) => Promise<GitExecutionResult>
  executePlan: (
    path: string,
    title: string,
    steps: PlanStep[],
    confirmations?: { rewrite?: boolean; destructive?: boolean },
    expected?: Checkout,
  ) => Promise<GitExecutionResult>
  rollback: (path: string, recordId: string, expected: Checkout) => Promise<GitExecutionResult>
  listRecovery: (path: string) => Promise<RecoveryRecord[] | GitExecutionResult>
  inspectDiff: (path: string, request: DiffRequest) => Promise<DiffResult>
  readReflog: (path: string) => Promise<GitExecutionResult>
  changeIndex: (path: string, file: string, action: 'stage' | 'unstage', expected: Checkout) => Promise<GitExecutionResult>
  diagnose: (text: string) => Promise<Diagnosis>
  getUpdateState: () => Promise<UpdateState>
  checkForUpdates: () => Promise<UpdateState>
  downloadUpdate: () => Promise<UpdateState>
  installUpdate: () => Promise<UpdateState>
  onUpdateState: (callback: (state: UpdateState) => void) => () => void
  onProgress: (callback: (line: string) => void) => () => void
}

declare global {
  interface Window {
    loomGit?: LoomGitBridge
  }
}
