import type { DiffRequest, DiffResult, PlanStep, ReflogEntry, RecoveryRecord, RepoSnapshot } from '@/types/git'
import { branchColors } from '@/data/git-data'

export const demoSnapshot: RepoSnapshot = {
  name: 'constellation',
  path: '/demo/constellation',
  currentBranch: 'feature/command-preview',
  detached: false,
  defaultBranch: 'main',
  defaultRemote: 'origin',
  upstream: { remote: 'origin', ref: 'refs/heads/feature/command-preview', head: '72ac19d8a8114f12b0f4cb37669e64f12d8b9002' },
  tracking: 'origin/feature/command-preview',
  ahead: 2,
  behind: 1,
  head: '9fd7c2e8a8114f12b0f4cb37669e64f12d8b9001',
  isDemo: true,
  operationInProgress: null,
  files: [
    { path: 'src/components/GraphScene.tsx', index: 'M', workingDir: ' ' },
    { path: 'src/lib/command-plan.ts', index: 'M', workingDir: 'M' },
    { path: 'tests/recovery.spec.ts', index: 'A', workingDir: ' ' },
    { path: 'docs/safety-model.md', index: '?', workingDir: '?' },
  ],
  branches: [
    { name: 'main', current: false, remote: false },
    { name: 'feature/command-preview', current: true, remote: false },
    { name: 'feature/error-lens', current: false, remote: false },
    { name: 'origin/main', current: false, remote: true },
    { name: 'origin/feature/command-preview', current: false, remote: true },
  ],
  remotes: [{ name: 'origin', url: 'https://github.com/loomgit/constellation.git' }],
  commits: [
    { hash: '9fd7c2e8a8114f12b0f4cb37669e64f12d8b9001', shortHash: '9fd7c2e', message: 'feat: 增加命令执行前的三维预览', author: '林默', date: '2026-11-12T10:42:00+08:00', parents: ['72ac19d'], refs: ['HEAD', 'feature/command-preview'], lane: 1, color: branchColors.pink },
    { hash: '72ac19d8a8114f12b0f4cb37669e64f12d8b9002', shortHash: '72ac19d', message: 'feat: 组合步骤支持风险预检', author: '林默', date: '2026-11-12T09:18:00+08:00', parents: ['c418ef2'], refs: [], lane: 1, color: branchColors.pink },
    { hash: 'e31b9088a8114f12b0f4cb37669e64f12d8b9003', shortHash: 'e31b908', message: 'fix: 同步冲突时保留原始证据', author: '周远', date: '2026-11-11T18:07:00+08:00', parents: ['c418ef2'], refs: ['origin/main'], lane: 0, color: branchColors.blue },
    { hash: 'c418ef28a8114f12b0f4cb37669e64f12d8b9004', shortHash: 'c418ef2', message: 'merge: 整合恢复点导航', author: '周远', date: '2026-11-11T15:26:00+08:00', parents: ['8a72bd1', 'b672e90'], refs: [], lane: 0, color: branchColors.green },
    { hash: 'b672e908a8114f12b0f4cb37669e64f12d8b9005', shortHash: 'b672e90', message: 'feat: 增加本地操作恢复时间线', author: '陈序', date: '2026-11-11T13:40:00+08:00', parents: ['51f2ab8'], refs: [], lane: 2, color: branchColors.orange },
    { hash: '8a72bd18a8114f12b0f4cb37669e64f12d8b9006', shortHash: '8a72bd1', message: 'refactor: 统一诊断规则严重级别', author: '周远', date: '2026-11-11T11:05:00+08:00', parents: ['51f2ab8'], refs: [], lane: 0, color: branchColors.green },
    { hash: '51f2ab88a8114f12b0f4cb37669e64f12d8b9007', shortHash: '51f2ab8', message: 'feat: 工作区支持自适应布局', author: '林默', date: '2026-11-10T17:22:00+08:00', parents: ['3159cc0'], refs: [], lane: 0, color: branchColors.green },
    { hash: '3159cc08a8114f12b0f4cb37669e64f12d8b9008', shortHash: '3159cc0', message: 'chore: 初始化 LoomGit 工作台', author: '陈序', date: '2026-11-10T14:02:00+08:00', parents: [], refs: ['v0.1.0'], lane: 0, color: branchColors.green },
  ],
}
const demoHashes = new Map(demoSnapshot.commits.map((commit) => [commit.shortHash, commit.hash]))
demoSnapshot.commits = demoSnapshot.commits.map((commit) => ({ ...commit, parents: commit.parents.map((parent) => demoHashes.get(parent) ?? parent) }))

export const demoRecovery: RecoveryRecord[] = [
  {
    id: 'demo-recovery-1', repoPath: '/demo/constellation', title: '同步个人功能分支', createdAt: '2026-11-12T10:38:00+08:00',
    preHead: '72ac19d8a8114f12b0f4cb37669e64f12d8b9002', backupRef: 'loomgit/backup/20261112-103800', stashHash: 'stash-demo-01',
    status: 'ready', commands: ['git fetch origin --prune', 'git rebase origin/main'], summary: '自动保存 4 个变更文件，并创建执行前恢复分支。',
  },
  {
    id: 'demo-recovery-2', repoPath: '/demo/constellation', title: '合并功能分支', createdAt: '2026-11-11T15:21:00+08:00',
    preHead: '8a72bd18a8114f12b0f4cb37669e64f12d8b9006', backupRef: 'loomgit/backup/20261111-152100', status: 'completed',
    commands: ['git merge --no-edit feature/recovery-timeline'], summary: '合并已验证，恢复点仍保留。',
  },
]

export function demoReflog(snapshot: RepoSnapshot): ReflogEntry[] {
  return snapshot.commits.slice(0, 12).map((commit, index) => ({
    hash: commit.hash, shortHash: commit.shortHash, summary: commit.message, selector: `HEAD@{${index}}`,
  }))
}

const demoPatches = [
  { path: 'src/components/GraphScene.tsx', status: 'M', added: 2, removed: 2,
    body: '@@ -12,3 +12,3 @@ function GraphScene() {\n-  const branch = branches[0]\n+  const branch = selectedBranch\n   const nodes = graph.nodes\n   return renderGraph(nodes, branch)\n@@ -48 +48 @@ function selectNode(id) {\n-  setFocus(null)\n+  setFocus(id)\n' },
  { path: 'src/lib/branches.ts', status: 'A', added: 3, removed: 0,
    body: '@@ -0,0 +1,3 @@\n+export function findBranch(branches, name) {\n+  return branches.find(branch => branch.name === name)\n+}\n' },
  { path: 'README.md', status: 'M', added: 1, removed: 1,
    body: '@@ -4,2 +4,2 @@\n-显示默认 Git 视图\n+显示所选分支的 Git 视图\n 保留操作记录\n' },
]

export function demoDiff(request: DiffRequest): DiffResult {
  if (request.kind === 'commit-files') return { ok: true, message: '', files: demoPatches }
  const patch = demoPatches.find((file) => file.path === request.path) ?? demoPatches[0]
  const name = request.path ?? patch.path
  const body = request.kind === 'commit' ? patch.body : '@@ -1,2 +1,2 @@\n-显示默认 Git 视图\n+显示' + (request.kind === 'worktree' ? '更新后的' : '已暂存的') + ' Git 视图\n 保留操作记录\n'
  return { ok: true, message: '', text: 'diff --git a/' + name + ' b/' + name + '\n--- a/' + name + '\n+++ b/' + name + '\n' + body }
}

export function simulatePlan(snapshot: RepoSnapshot, steps: PlanStep[]): RepoSnapshot {
  let state = { ...snapshot, commits: [...snapshot.commits] }
  const refs = new Map(state.branches.map((branch) => [branch.name,
    state.commits.find((commit) => commit.refs.includes(branch.name))?.hash || state.head]))
  const allParents = (hash: string) => state.commits.find((commit) => commit.hash === hash)?.parents ?? []
  const resolve = (target: string) => {
    if (target === 'HEAD') return state.head
    if (/^HEAD~\d+$/.test(target)) {
      let hash = state.head
      for (let index = 0; index < Math.min(Number(target.slice(5)), state.commits.length); index += 1) hash = allParents(hash)[0] || hash
      return hash
    }
    return refs.get(target) || state.commits.find((commit) => commit.hash.startsWith(target))?.hash || state.head
  }
  let stash = snapshot.files
  for (const { operation, params } of steps) {
    const target = params?.target ? resolve(String(params.target)) : state.head
    if (operation === 'switch' || operation === 'branch') {
      const currentBranch = String(params?.branch)
      const head = operation === 'switch' ? resolve(currentBranch) : state.head
      if (!state.branches.some((branch) => branch.name === currentBranch && !branch.remote)) {
        state.branches = [...state.branches, { name: currentBranch, remote: false, current: true }]
      }
      state = { ...state, currentBranch, head, detached: false }
    }
    if (operation === 'recovery') {
      const name = String(params?.branch)
      refs.set(name, target)
      state.branches = [...state.branches, { name, remote: false, current: false }]
    }
    if (operation === 'pull' || operation === 'rebase') state.behind = 0
    if (operation === 'push') state.ahead = 0
    if (operation === 'stash') {
      stash = state.files
      state.files = []
    }
    if (operation === 'stash-pop') state.files = stash
    if (operation === 'reset-hard' || operation === 'reset-soft') state.head = target
    if (operation === 'reset-hard') state.files = []
    if (operation === 'commit') {
      state.files = params?.stagedOnly ? state.files
        .filter((file) => file.index === '?' || file.workingDir !== ' ')
        .map((file) => file.index === '?' ? file : { ...file, index: ' ' }) : []
    }
    if (['commit', 'revert', 'merge', 'rebase', 'cherry-pick'].includes(operation)) {
      const hash = [...crypto.getRandomValues(new Uint8Array(20))].map((byte) => byte.toString(16).padStart(2, '0')).join('')
      const messages: Partial<Record<PlanStep['operation'], string>> = {
        commit: String(params?.message || ''), revert: `revert: ${target.slice(0, 7)}`,
        merge: `merge: ${params?.target}`, rebase: `rebase: ${params?.target}`, 'cherry-pick': `cherry-pick: ${target.slice(0, 7)}`,
      }
      state.commits = [{
        hash, shortHash: hash.slice(0, 7), message: messages[operation] || '', author: '你', date: new Date().toISOString(),
        parents: operation === 'merge' && target !== state.head ? [state.head, target] : [state.head], refs: [], lane: 1, color: branchColors.pink,
      }, ...state.commits]
      state.head = hash
      state.ahead += 1
    }
    refs.set(state.currentBranch, state.head)
  }
  return {
    ...state,
    branches: state.branches.map((branch) => ({ ...branch, current: !branch.remote && branch.name === state.currentBranch })),
    commits: state.commits.map((commit) => ({
      ...commit, refs: [
        ...(commit.hash === state.head ? ['HEAD'] : []),
        ...[...refs].filter(([, hash]) => hash === commit.hash).map(([ref]) => ref),
        ...commit.refs.filter((ref) => ref !== 'HEAD' && !refs.has(ref)),
      ],
    })),
  }
}
