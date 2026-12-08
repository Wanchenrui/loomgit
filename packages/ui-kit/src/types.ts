export interface ProtectionCheck {name: string; ok: boolean; detail: unknown}
export function protectionDetail(check: ProtectionCheck) {
  const value = check.detail
  const result = check.ok ? '通过' : '未满足'
  if (value === null || typeof value === 'boolean' || value === undefined) return result
  if (typeof value !== 'object') return result + ' / ' + String(value)
  if ('remaining' in value) return result + ' / 还需 ' + value.remaining + ' 人审批'
  if ('requiresRequest' in value && value.requiresRequest) return result + ' / 须通过评审请求合并'
  if ('branch' in value) return result + ' / ' + value.branch
  return result
}
export type SourceLocation = {path: string; startLine?: number; endLine?: number; commit?: string}
export type DraftStep = Pick<PlanStep, 'operation' | 'params'>
export interface WorkbenchClient {
  editor?: boolean
  languageModel?: boolean
  subscribe?(listener: (method: string, params: Record<string, unknown>) => void): () => void
  request<T>(method: string, params: Record<string, unknown>): Promise<T>
}

export interface WorkbenchProps {
  client: WorkbenchClient
  chooseDirectory?: () => Promise<string | null>
  initialPath?: string
}

export type Section = 'changes' | 'branches' | 'history' | 'shelves' | 'recovery' | 'collaboration'
export interface Checkout {
  head: string
  currentBranch: string
  detached: boolean
  upstream?: { remote: string; ref: string; head: string } | null
}
export interface ChangedFile { path: string; originalPath?: string; index: string; workingDir: string; dirtySubmodule?: boolean; pointerChanged?: boolean }
export interface Branch { name: string; current: boolean; remote: boolean; hash: string; upstream?: Checkout['upstream'] }
export interface Commit { hash: string; shortHash: string; parents: string[]; message: string; author: string; date: string; refs: string[]; lane?: number }
export interface Stash { selector: string; hash: string; message: string }
export interface Worktree { path: string; head: string; branch: string; locked?: boolean; prunable?: boolean }
export interface Snapshot extends Checkout {
  historyVersion?: string | null
  name: string
  path: string
  files: ChangedFile[]
  branches: Branch[]
  commits: Commit[]
  remotes: {name: string; url: string}[]
  stashes: Stash[]
  worktrees: Worktree[]
  defaultRemote: string
  tracking: string
  ahead: number
  behind: number
  bisectActive?: boolean
  hasConflicts?: boolean
  operationInProgress?: string | null
}
export interface ReflogEntry { hash: string; shortHash: string; selector: string; summary: string }
export interface Recovery {
  id: string; title: string; status: string; createdAt: string; summary: string
  branch?: string; preHead: string; backupRef?: string; commands: string[]
}
export type DiffRequest = { kind: 'worktree' | 'staged'; path: string } | { kind: 'stash'; hash: string } | { kind: 'commit'; hash: string; path?: string; originalPath?: string }
export interface Hunk {id: string; header: string; lines: {kind: 'add'|'delete'|'context'; text: string; oldLine?: number; newLine?: number; lineIndex: number}[]}
export interface Basket {id: string; name: string; locked: boolean}
export interface Ledger {baskets: Basket[]; assignments: Record<string,{basket:string; hunks:Record<string,string>}>}
export type WriteAction = (method: string, params: Record<string, unknown>, label:string) => Promise<boolean>
export interface TrashEntry {id:string; path:string; createdAt:string; encoding:string}
export interface StructuredDiff {
  pluginId: string
  groups: {name: string; changes: {key: string; kind: 'added' | 'modified' | 'removed'; old: string | null; new: string | null}[]}[]
  normalizedBefore: string; normalizedAfter: string; rawBefore: string; rawAfter: string
}
export interface DiffResult { structured?: StructuredDiff; structuredError?: string; encoding?:string; hasBom?:boolean; eol?:string; fileSha?:string; hunks?:Hunk[]; ok?: boolean; text?: string; message?: string; truncated?: boolean }
export interface Execution { ok: boolean; message: string; snapshot?: Snapshot; warning?: string }
export type OperationId = 'fetch' | 'pull' | 'push' | 'commit' | 'branch' | 'switch' | 'merge' | 'rebase'
  | 'cherry-pick' | 'stash' | 'stash-pop' | 'reset-soft' | 'reset-hard' | 'revert' | 'recovery' | 'reflog'
export type RiskLevel = 'safe' | 'caution' | 'danger'
export interface PlanStep { id: string; operation: OperationId; title: string; command: string; explanation: string; params: Record<string, string | boolean | number> }

export function checkoutFor({head, currentBranch, detached, upstream}: Checkout): Checkout {
  return { head, currentBranch, detached, ...(upstream ? { upstream } : {}) }
}
export function errorMessage(error: unknown) {
  return error instanceof Error ? error.message : String(error)
}
