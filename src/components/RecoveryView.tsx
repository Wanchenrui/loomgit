import { ArchiveRestore, Check, Clock3, GitBranch, History, RotateCcw } from 'lucide-react'
import type { RecoveryRecord } from '@/types/git'

interface RecoveryViewProps {
  records: RecoveryRecord[]
  busy: boolean
  demo: boolean
  canRestoreDemo: (id: string) => boolean
  onRollback: (record: RecoveryRecord) => void
  onRescue: (target: string) => void
  onReflog: () => void
}

const formatDate = new Intl.DateTimeFormat('zh-CN', { month: '2-digit', day: '2-digit', hour: '2-digit', minute: '2-digit', hour12: false })
const statuses: Record<RecoveryRecord['status'], string> = {
  ready: '可恢复', failed: '执行中断', 'rollback-failed': '回滚中断',
  completed: '已回滚', remote: '远程 / 只读', recorded: '已记录', running: '待核对',
}

export function RecoveryView({ records, busy, demo, canRestoreDemo, onRollback, onRescue, onReflog }: RecoveryViewProps) {
  return (
    <div className="recovery-view view-enter">
      <header className="view-heading recovery-heading">
        <div><h1>恢复记录</h1><p>查看执行记录、执行前提交和保存的工作区快照。</p></div>
        <button type="button" className="secondary-button" disabled={busy} onClick={onReflog}><History />查看引用日志</button>
      </header>
      <div className="recovery-timeline">
        {records.map((record) => {
          const example = demo && record.id.startsWith('demo-recovery')
          const backup = record.backupRef
          const conflictFiles = record.conflictRef
          const canRollback = demo ? canRestoreDemo(record.id) :
            Boolean(record.preHead && record.backupRef) && ['ready', 'failed'].includes(record.status)
          const stashRef = record.stashRef || record.stashHash
          const saved = [...new Set([stashRef, ...(record.protectedChanges ?? [])].filter((ref): ref is string => Boolean(ref)))]
          return (
            <article className="recovery-record" key={record.id}>
              <div className={`recovery-marker status-${record.status}`}>{record.status === 'completed' ? <Check /> : <Clock3 />}</div>
              <div className="recovery-body">
                <div className="recovery-title-line"><div><h2>{record.title}</h2><time>{formatDate.format(new Date(record.createdAt))}</time></div><span className={`recovery-status status-${record.status}`}>{example ? '演示示例' : statuses[record.status]}</span></div>
                <p>{record.summary}</p>
                <div className="recovery-refs">
                  {record.branch && <span><GitBranch />{record.branch}</span>}
                  {record.preHead && <code title={record.preHead}>执行前 {record.preHead.slice(0, 12)}</code>}
                  {record.backupRef && <code>{record.backupRef}</code>}
                </div>
                <details className="recovery-commands">
                  <summary>查看命令与保护引用</summary>
                  {record.commands.map((command, index) => <code key={`${command}-${index}`}>{command}</code>)}
                  {record.rollbackRef && <code>回滚前提交 {record.rollbackRef}</code>}
                  {conflictFiles && <code>回滚前冲突文件 {conflictFiles}</code>}
                  {record.rollbackRefs?.map(({ ref, backup }) => <code key={backup}>{ref} → {backup}</code>)}
                  {saved.map((ref) => <code key={ref}>git stash apply --index {ref}</code>)}
                </details>
              </div>
              <div className="recovery-action">
                {canRollback && <button type="button" disabled={busy} onClick={() => onRollback(record)}><RotateCcw />回到此节点前</button>}
                {!demo && backup && <button type="button" disabled={busy} onClick={() => onRescue(backup)}><GitBranch />从备份创建分支</button>}
                {!demo && conflictFiles && <button type="button" disabled={busy} onClick={() => onRescue(conflictFiles)}><GitBranch />找回冲突文件</button>}
              </div>
            </article>
          )
        })}
        {records.length === 0 && <div className="empty-state"><ArchiveRestore /><p>还没有恢复记录。</p></div>}
      </div>
    </div>
  )
}
