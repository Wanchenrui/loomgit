import { useState, type ReactNode } from 'react'
import { ArrowDown, ArrowLeft, ArrowUp, FileCode2, GitBranch, GitCommitHorizontal, History, Plus, RotateCcw, ShieldCheck, UserRound } from 'lucide-react'
import { CommitGraph } from '@/components/CommitGraph'
import type { DiffTarget } from '@/components/WorkbenchDialogs'
import type { ChangedFile, CommitNode, RepoSnapshot } from '@/types/git'

type CommitAction = 'revert' | 'cherry-pick' | 'recovery'

interface WorkspaceViewProps {
  snapshot: RepoSnapshot
  busy: boolean
  selectedCommit: CommitNode | null
  onSelectCommit: (commit: CommitNode | null) => void
  onCommitAction: (operation: CommitAction, commit: CommitNode) => void
  onDiff: (target: DiffTarget) => void
  onIndex: (file: string, action: 'stage' | 'unstage') => void
  onCommitChanges: (stagedOnly: boolean) => void
  children: ReactNode
}

const dateFormat = new Intl.DateTimeFormat('zh-CN', { dateStyle: 'medium', timeStyle: 'short' })
const isStaged = (file: ChangedFile) => ![' ', '?'].includes(file.index)
const isUnstaged = (file: ChangedFile) => file.workingDir !== ' '
const isConflict = (file: ChangedFile) => /U/.test(file.index + file.workingDir) || ['AA', 'DD'].includes(file.index + file.workingDir)

function CommitInspector({ commit, busy, onBack, onDiff, onAction }: {
  commit: CommitNode
  busy: boolean
  onBack: () => void
  onDiff: () => void
  onAction: (operation: CommitAction) => void
}) {
  return (
    <aside className="commit-inspector">
      <button type="button" className="back-button" onClick={onBack}><ArrowLeft />返回操作组合</button>
      <div className="commit-detail-hero"><GitCommitHorizontal style={{ color: commit.color }} /><h2>{commit.message || '无提交说明'}</h2><code>{commit.hash}</code></div>
      <dl className="commit-detail-list">
        <div><dt><UserRound />作者</dt><dd>{commit.author}</dd></div>
        <div><dt><History />提交时间</dt><dd>{commit.date && dateFormat.format(new Date(commit.date))}</dd></div>
        <div><dt><GitBranch />父提交</dt><dd>{commit.parents.length ? commit.parents.map((parent) => <code key={parent}>{parent.slice(0, 7)}</code>) : '根提交'}</dd></div>
      </dl>
      {commit.refs.length > 0 && <div className="affect-tags">{commit.refs.map((ref) => <span key={ref}>{ref}</span>)}</div>}
      <div className="commit-safe-actions">
        <button type="button" className="primary-button full-button" disabled={busy} onClick={onDiff}><FileCode2 />查看提交差异</button>
        <button type="button" className="secondary-button full-button" disabled={busy} onClick={() => onAction('cherry-pick')}><Plus />摘取到当前分支</button>
        <button type="button" className="secondary-button full-button" disabled={busy} onClick={() => onAction('revert')}><RotateCcw />生成反向提交</button>
        <button type="button" className="secondary-button full-button" disabled={busy} onClick={() => onAction('recovery')}><ShieldCheck />创建恢复分支</button>
      </div>
    </aside>
  )
}

export function WorkspaceView({ snapshot, busy, selectedCommit, onSelectCommit, onCommitAction, onCommitChanges, onDiff, onIndex, children }: WorkspaceViewProps) {
  const [fileFilter, setFileFilter] = useState<'全部' | '已暂存' | '未暂存'>('全部')
  const files = snapshot.files.filter((file) => fileFilter === '全部' || (fileFilter === '已暂存' ? isStaged(file) : isUnstaged(file)))
  const count = snapshot.files.filter(isStaged).length
  const conflicts = snapshot.files.some(isConflict)
  const interrupted = Boolean(snapshot.operationInProgress || conflicts)
  return (
    <div className="workspace-view view-enter">
      <section className="workspace-main">
        <div className="repo-status-strip">
          <div><GitBranch /><strong>{snapshot.detached ? '游离 HEAD' : snapshot.currentBranch}</strong><span>{snapshot.head ? '当前检出' : '尚无提交'}</span></div>
          {snapshot.tracking && snapshot.upstream?.head
            ? <div className="branch-divergence" title={snapshot.tracking}><span><ArrowUp />领先 {snapshot.ahead}</span><span><ArrowDown />落后 {snapshot.behind}</span></div>
            : <div><span>{snapshot.tracking ? `上游引用不可用 · ${snapshot.tracking}` : '尚无跟踪上游'}</span></div>}
          {interrupted && <div className="repo-health is-interrupted"><i />{snapshot.operationInProgress ? `${snapshot.operationInProgress} 等待处理` : '有未合并文件'}</div>}
        </div>
        <section className="changed-files">
          <header className="section-heading">
            <h2>变更文件 <span>{snapshot.files.length}</span></h2>
            <div className="file-actions">
              <button type="button" className="secondary-button" onClick={() => onCommitChanges(true)} disabled={busy || interrupted || count === 0}>提交已暂存{count > 0 && ` (${count})`}</button>
              <button type="button" className="secondary-button" onClick={() => onCommitChanges(false)} disabled={busy || interrupted || snapshot.files.length === 0}>提交全部</button>
            </div>
          </header>
          <div className="file-filter" aria-label="变更文件筛选">
            {(['全部', '已暂存', '未暂存'] as const).map((filter) => <button type="button" aria-pressed={fileFilter === filter} className={fileFilter === filter ? 'active' : ''} onClick={() => setFileFilter(filter)} key={filter}>{filter}</button>)}
          </div>
          <div className="file-rows">
            {files.map((file) => {
              const staged = isStaged(file)
              const unstaged = isUnstaged(file)
              const conflict = isConflict(file)
              const status = conflict ? '冲突' : file.index === '?' ? '未跟踪' : staged && unstaged ? '已暂存 + 工作区' : staged ? '已暂存' : '工作区'
              const name = [file.originalPath, file.path].filter(Boolean).join(' → ')
              return (
                <div className="file-row" key={file.path}>
                  <button type="button" className="file-open" disabled={busy} title={name} onClick={() => onDiff({ file: file.path, originalPath: file.originalPath, staged, unstaged })}>
                    <span className={`file-status ${file.index === '?' ? 'is-new' : ''}`} title={status}>{conflict ? '!' : file.index === '?' ? 'U' : staged ? file.index : file.workingDir}</span>
                    <FileCode2 /><code>{name}</code><span className="file-scope">{status}</span>
                  </button>
                  <div className="file-actions">
                    {unstaged && <button type="button" disabled={busy || interrupted} onClick={() => onIndex(file.path, 'stage')} aria-label={`暂存 ${file.path}`}>暂存</button>}
                    {staged && <button type="button" disabled={busy || interrupted} onClick={() => onIndex(file.path, 'unstage')} aria-label={`取消暂存 ${file.path}`}>取消暂存</button>}
                  </div>
                </div>
              )
            })}
            {files.length === 0 && <div className="empty-files">{snapshot.files.length === 0 ? '工作区干净。' : '当前筛选下没有文件。'}</div>}
          </div>
        </section>
        <CommitGraph commits={snapshot.commits} selectedHash={selectedCommit?.hash} onSelect={onSelectCommit} />
      </section>
      {selectedCommit ? <CommitInspector commit={selectedCommit} busy={busy} onBack={() => onSelectCommit(null)}
        onDiff={() => onDiff({ commit: selectedCommit })} onAction={(operation) => onCommitAction(operation, selectedCommit)} /> : children}
    </div>
  )
}
