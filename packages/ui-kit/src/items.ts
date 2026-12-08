import type { Ledger, TrashEntry, Branch, ChangedFile, Commit, Recovery, ReflogEntry, Section, Snapshot, Stash, Worktree } from './types'

export const sections: { id: Section; title: string; empty: string }[] = [
  {id: 'changes', title: '工作区变更', empty: '工作区干净'},
  {id: 'branches', title: '分支与远端', empty: '尚无分支或远端'},
  {id: 'history', title: '提交历史', empty: '尚无提交'},
  {id: 'shelves', title: '搁置与工作树', empty: '没有搁置或工作树记录'},
  {id: 'recovery', title: '恢复与时光机', empty: '尚无操作快照'},
  {id: 'collaboration', title: '协同与插件', empty: '尚无协同项目'},
]

type Target =
  | { kind: 'worktree' | 'staged'; file: ChangedFile }
  | { kind: 'branch'; branch: Branch }
  | { kind: 'remote'; url: string }
  | { kind: 'commit'; commit: Commit }
  | { kind: 'stash'; stash: Stash }
  | { kind: 'tree'; tree: Worktree }
  | { kind: 'asset'; asset: 'tag' | 'submodule' | 'lfs' }
  | { kind: 'record'; record: Recovery }
  | { kind: 'trash'; entry: TrashEntry }
  | { kind: 'reflog'; entry: ReflogEntry }
  | { kind: 'forge' | 'plugins' }

export interface Row { key: string; label: string; group: string; detail?: string; mark?: string; target: Target }

export function sectionRows(repo: Snapshot, records: Recovery[], reflog: ReflogEntry[], ledger?:Ledger, trash:TrashEntry[] = []): Record<Section, Row[]> {
  const changes: Row[] = []
  for (const kind of ['worktree', 'staged'] as const) {
    for (const file of repo.files) {
      const status = kind === 'staged' ? file.index : file.workingDir
      if (!status.trim() || (kind === 'staged' && status === '?')) continue
      const slash = file.path.lastIndexOf('/')
      const assigned = ledger?.assignments[file.path]
      const owner = ledger?.baskets.find(b=>b.id===(assigned?.basket || 'default'))
      const suffix = assigned && Object.keys(assigned.hunks).length ? ' · 分块归属' : ''
      changes.push({key: kind + ':' + file.path, label: file.path.slice(slash + 1), detail: file.path.slice(0, Math.max(0, slash)),
        group: (owner ? owner.name + (owner.locked ? '（锁定）' : '') + ' / ' : '') + (kind === 'staged' ? '已暂存' : '未暂存') + suffix, mark: status, target: {kind, file}})
    }
  }
  return {
    changes: changes.sort((a,b)=>a.group.localeCompare(b.group)),
    branches: [
      ...repo.branches.map((branch): Row => ({key: (branch.remote ? 'remote-ref:' : 'local:') + branch.name, label: branch.name,
        group: branch.remote ? '远程跟踪分支' : '本地分支', detail: branch.current ? 'HEAD' : undefined, target: {kind: 'branch', branch}})),
      ...repo.remotes.map((remote): Row => ({key: 'remote:' + remote.name, label: remote.name, group: '远端地址', target: {kind: 'remote', url: remote.url}}))
    ],
    history: repo.commits.map((commit) => ({key: commit.hash, label: commit.message || '无提交说明', detail: commit.shortHash, group: '最近提交', target: {kind: 'commit', commit}})),
    shelves: [
      ...repo.stashes.map((stash): Row => ({key: stash.selector, label: stash.message, detail: stash.selector, group: '搁置', target: {kind: 'stash', stash}})),
      ...repo.worktrees.map((tree): Row => ({key: tree.path, label: tree.branch?.replace(/^refs\/heads\//, '') || '分离的 HEAD', detail: tree.path, group: '工作树', target: {kind: 'tree', tree}})),
      ...([['submodule','子模块'],['tag','标签'],['lfs','LFS 文件与锁']] as const).map(([asset,label]): Row => ({key:asset,label,group:'仓库资产',target:{kind:'asset',asset}})),
    ],
    collaboration: [
      {key: 'forge', label: '评审与流水线', group: '远端协同', target: {kind: 'forge'}},
      {key: 'plugins', label: '插件管理', group: '本地扩展', target: {kind: 'plugins'}},
    ],
    recovery: [
      ...trash.map((entry):Row=>({key:'trash:'+entry.id,label:entry.path,detail:entry.createdAt,group:'防误删回收站',target:{kind:'trash',entry}})),
      ...records.map((record): Row => ({key: record.id, label: record.title, detail: recoveryLabel(record.status), group: '事务快照', target: {kind: 'record', record}})),
      ...reflog.map((entry, i): Row => ({key: 'reflog:' + i, label: entry.summary, detail: entry.selector, group: 'Git 引用日志', target: {kind: 'reflog', entry}})),
    ],
  }
}

export function recoveryLabel(status: string) {
  const names: Record<string, string> = {ready: '可恢复', failed: '执行中断', completed: '已恢复', remote: '远程操作', recorded: '已记录', running: '执行中', 'rollback-failed': '恢复中断'}
  return names[status] || status
}
export function canRestore(record: Recovery) {
  return Boolean(record.preHead) && ['ready', 'failed'].includes(record.status)
}
