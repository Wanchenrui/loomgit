import { useEffect, useState } from 'react'
import { AlertTriangle, ArchiveRestore, GitPullRequest, LoaderCircle, RotateCcw, ShieldCheck } from 'lucide-react'
import { operationPolicy } from '../../shared/plan.mjs'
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

export function DiffDialog({ target, loadDiff, onClose }: {
  target: DiffTarget
  loadDiff: (request: DiffRequest) => Promise<DiffResult>
  onClose: () => void
}) {
  const [kind, setKind] = useState<'worktree' | 'staged'>('file' in target && !target.unstaged ? 'staged' : 'worktree')
  const [results, setResults] = useState<Partial<Record<DiffRequest['kind'], DiffResult>>>({})
  const requestKind = 'commit' in target ? 'commit' : kind
  const result = results[requestKind]
  useEffect(() => {
    let active = true
    const request: DiffRequest = 'commit' in target ? { kind: 'commit', hash: target.commit.hash } : { kind, path: target.file }
    void loadDiff(request).then((next) => {
      if (active) setResults((previous) => ({ ...previous, [request.kind]: next }))
    }).catch((error: unknown) => {
      if (active) setResults((previous) => ({ ...previous, [request.kind]: { ok: false, message: String(error) } }))
    })
    return () => { active = false }
  }, [kind, loadDiff, target])

  return (
    <Dialog open onOpenChange={(open) => { if (!open) onClose() }}>
      <DialogContent className="diff-dialog">
        <DialogHeader>
          <DialogTitle>{'commit' in target ? '提交差异' : '文件差异'}</DialogTitle>
          <DialogDescription>{'commit' in target ? `${target.commit.shortHash} · ${target.commit.message}` : [target.originalPath, target.file].filter(Boolean).join(' → ')}</DialogDescription>
        </DialogHeader>
        {'file' in target && target.staged && target.unstaged && (
          <div className="segmented-control" aria-label="差异范围">
            <button type="button" className={kind === 'worktree' ? 'active' : ''} aria-pressed={kind === 'worktree'} onClick={() => setKind('worktree')}>工作区</button>
            <button type="button" className={kind === 'staged' ? 'active' : ''} aria-pressed={kind === 'staged'} onClick={() => setKind('staged')}>已暂存</button>
          </div>
        )}
        {!result && <p className="detail-message" role="status"><LoaderCircle className="spin" />正在读取差异…</p>}
        {result && !result.ok && <p className="form-error" role="alert">{result.diagnosis?.evidence || result.message}</p>}
        {result?.ok && result.text && <pre className="diff-output" tabIndex={0}>{result.text.split('\n').map((line, index) => (
          <span key={index} className={line.startsWith('+++') || line.startsWith('---') || line.startsWith('@@') ? 'diff-header'
            : line.startsWith('+') ? 'diff-add' : line.startsWith('-') ? 'diff-remove' : undefined}>{line}{'\n'}</span>
        ))}</pre>}
        {result?.ok && !result.text && <p className="detail-message">此范围没有差异。</p>}
        {result?.truncated && <p className="detail-message">显示前 100,000 个字符。</p>}
      </DialogContent>
    </Dialog>
  )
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
