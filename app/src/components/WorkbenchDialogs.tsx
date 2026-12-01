import { useEffect, useMemo, useState } from 'react'
import { AlertTriangle, ArchiveRestore, GitPullRequest, LoaderCircle, RotateCcw, ShieldCheck } from 'lucide-react'
import { operationPolicy } from '../../shared/plan.mjs'
import { DiffMessage, DiffReview, FileNavigator } from '@/components/DiffReview'
import { RiskBadge } from '@/components/PlanInspector'
import { Dialog, DialogContent, DialogDescription, DialogHeader, DialogTitle } from '@/components/ui/dialog'
import type { CommitNode, DiffRequest, DiffResult, Recipe, RecoveryRecord, ReflogEntry, RepoSnapshot } from '@/types/git'

export function ExecutionDialog({ plan, snapshot, onClose, onConfirm }: {
  plan: Recipe
  snapshot: RepoSnapshot
  onClose: () => void
  onConfirm: () => void
}) {
  const [accepted, setAccepted] = useState(false)
  const backup = snapshot.head && plan.steps.some((step) => operationPolicy(step.operation).changesWorktree)
  return (
    <Dialog open onOpenChange={(open) => { if (!open) onClose() }}>
      <DialogContent className="confirm-dialog">
        <DialogHeader>
          <div className="dialog-operation-label"><ShieldCheck />执行前核对</div>
          <DialogTitle>{plan.title}</DialogTitle>
          <DialogDescription>{snapshot.name} / {snapshot.detached ? '游离 HEAD' : snapshot.currentBranch}{snapshot.head ? ` · ${snapshot.head.slice(0, 12)}` : ' · 尚无提交'}</DialogDescription>
        </DialogHeader>
        <div className="preflight-summary">
          <div><span>风险等级</span><RiskBadge risk={plan.risk} /></div>
          <div><span>执行步骤</span><strong>{plan.steps.length} 步</strong></div>
          <div><span>本地恢复点</span><strong>{backup ? '执行前保存' : '本次无需保存'}</strong></div>
        </div>
        <div className="preflight-commands">{plan.steps.map((step) => <code key={step.id}>{step.command}</code>)}</div>
        {plan.risk === 'danger' && <div className="danger-explanation"><AlertTriangle /><p>请核对目标提交与分支。带租约推送时，远程分支必须仍指向此处显示的提交。</p></div>}
        <label className="check-label confirm-check"><input type="checkbox" checked={accepted} onChange={(event) => setAccepted(event.target.checked)} /><span>我已核对当前分支、目标与影响范围</span></label>
        <button type="button" className="primary-button full-button" disabled={!accepted} onClick={onConfirm}><GitPullRequest />确认并执行组合</button>
      </DialogContent>
    </Dialog>
  )
}

export function RollbackDialog({ record, onClose, onConfirm, demo, busy }: {
  record: RecoveryRecord
  onClose: () => void
  onConfirm: () => void
  demo: boolean
  busy: boolean
}) {
  return (
    <Dialog open onOpenChange={(open) => { if (!open && !busy) onClose() }}>
      <DialogContent className="confirm-dialog" showCloseButton={!busy}>
        <DialogHeader>
          <div className="dialog-operation-label"><RotateCcw />{demo ? '演示快照回滚' : '本地回滚'}</div>
          <DialogTitle>恢复到这次操作之前？</DialogTitle>
          <DialogDescription>{record.title} · {record.branch || '当前分支'}</DialogDescription>
        </DialogHeader>
        <div className="rollback-target"><span>恢复到提交</span><code>{record.preHead}</code></div>
        <div className="danger-explanation"><AlertTriangle /><p>{demo
          ? '将恢复演示仓库的提交图、分支和文件状态。'
          : '将恢复起始分支、提交和已保存的改动。回滚前的新改动会另存到保护引用；远程推送需要单独处理。'}</p></div>
        <button type="button" className="primary-button full-button" disabled={busy} onClick={onConfirm}>{busy ? <LoaderCircle className="spin" /> : <RotateCcw />}{busy ? '正在恢复…' : '确认回滚'}</button>
      </DialogContent>
    </Dialog>
  )
}

export type DiffTarget = { file: string; originalPath?: string; staged: boolean; unstaged: boolean } | { commit: CommitNode }

function useDiff(request: DiffRequest | null, load: (request: DiffRequest) => Promise<DiffResult>) {
  const [reply, setReply] = useState<{ request: DiffRequest; result: DiffResult }>()
  useEffect(() => {
    if (!request) return
    let active = true
    const receive = (result: DiffResult) => { if (active) setReply({ request, result }) }
    void load(request).then(receive, (error: unknown) => receive({ ok: false, message: String(error) }))
    return () => { active = false }
  }, [request, load])
  return request === reply?.request ? reply?.result : undefined
}

export function DiffDialog({ target, loadDiff, onClose }: {
  target: DiffTarget
  loadDiff: (request: DiffRequest) => Promise<DiffResult>
  onClose: () => void
}) {
  const [kind, setKind] = useState<'worktree' | 'staged'>('file' in target && !target.unstaged ? 'staged' : 'worktree')
  const [query, setQuery] = useState('')
  const [selection, setSelection] = useState('')
  const [showFiles, setShowFiles] = useState(false)
  const [expandedPath, setExpandedPath] = useState<string>()
  const [split, setSplit] = useState(() => window.innerWidth >= 1100)
  const listRequest = useMemo<DiffRequest | null>(() => 'commit' in target ? { kind: 'commit-files', hash: target.commit.hash } : null, [target])
  const manifest = useDiff(listRequest, loadDiff)
  const files = manifest?.files
  const term = query.trim().toLowerCase()
  const visible = useMemo(() => files?.filter(f => [f.path, f.originalPath].some(p => p?.toLowerCase().includes(term))) ?? [], [files, term])
  const file = visible.find(f => f.path === selection) ?? visible[0]
  const path = 'file' in target ? target.file : file?.path ?? ''
  const scopeKey = kind + ':' + path
  const expanded = expandedPath === scopeKey
  const request = useMemo<DiffRequest | null>(() => {
    if ('file' in target) return { kind, path: target.file, expanded }
    return file ? { kind: 'commit', hash: target.commit.hash, path: file.path, originalPath: file.originalPath, expanded } : null
  }, [expanded, file, kind, target])
  const result = useDiff(request, loadDiff)
  return <Dialog open onOpenChange={open => { if (!open) onClose() }}>
    <DialogContent className="diff-dialog">
      <DialogHeader className="diff-title">
        <DialogTitle>{'commit' in target ? '提交差异' : '文件差异'}</DialogTitle>
        <DialogDescription>{'commit' in target ? <><code>{target.commit.shortHash}</code> {target.commit.message}</>
          : [target.originalPath, target.file].filter(Boolean).join(' → ')}</DialogDescription>
      </DialogHeader>
      {'file' in target && target.staged && target.unstaged && <div className="diff-scope segmented-control" aria-label="差异范围">
        <button className={kind === 'worktree' ? 'active' : ''} aria-pressed={kind === 'worktree'} onClick={() => setKind('worktree')}>工作区</button>
        <button className={kind === 'staged' ? 'active' : ''} aria-pressed={kind === 'staged'} onClick={() => setKind('staged')}>已暂存</button>
      </div>}
      <div className={'diff-body' + (files?.length ? ' has-files' : '') + (showFiles ? ' show-files' : '')}>
        {!!files?.length && <FileNavigator files={files} visible={visible} current={file?.path} query={query} onQuery={setQuery}
          onSelect={path => { setSelection(path); setShowFiles(false) }} />}
        {'commit' in target && !files?.length ? <DiffMessage result={manifest} empty="此提交没有文件变更。" />
          : path ? <DiffReview key={scopeKey} file={file} path={path} result={result} split={split} onSplit={setSplit}
            onExpand={expanded ? undefined : () => setExpandedPath(scopeKey)}
            onShowFiles={files?.length ? () => setShowFiles(true) : undefined} />
          : <div className="diff-no-match"><p>没有匹配的文件</p><button className="secondary-button" onClick={() => setQuery('')}>清除筛选</button></div>}
      </div>
    </DialogContent>
  </Dialog>
}

export function ReflogDialog({ entries, onClose, onRescue }: {
  entries: ReflogEntry[]
  onClose: () => void
  onRescue: (entry: ReflogEntry) => void
}) {
  return (
    <Dialog open onOpenChange={(open) => { if (!open) onClose() }}>
      <DialogContent className="confirm-dialog">
        <DialogHeader><DialogTitle>HEAD 引用日志</DialogTitle><DialogDescription>从最近的 30 条记录中选择要保留的提交。</DialogDescription></DialogHeader>
        <div className="reflog-list">
          {entries.map((entry) => (
            <div key={entry.selector} className="reflog-entry">
              <div><code>{entry.shortHash} · {entry.selector}</code><p>{entry.summary}</p></div>
              <button type="button" className="secondary-button" onClick={() => onRescue(entry)}><ArchiveRestore />用于恢复</button>
            </div>
          ))}
          {!entries.length && <p className="detail-message">当前仓库没有 HEAD 引用日志。</p>}
        </div>
      </DialogContent>
    </Dialog>
  )
}
