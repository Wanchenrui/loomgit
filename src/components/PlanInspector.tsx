import { ArrowDown, ArrowUp, Box, Check, ChevronRight, Pencil, Play, Plus, ShieldCheck, Trash2, TriangleAlert } from 'lucide-react'
import { operationMap } from '@/data/git-data'
import { useOperationPreview } from '@/components/OperationPreview'
import { operationPolicy } from '../../shared/plan.mjs'
import type { OperationId, PlanStep, Recipe, RepoSnapshot, RiskLevel } from '@/types/git'

export function RiskBadge({ risk }: { risk: RiskLevel }) {
  return <span className={`risk-badge risk-${risk}`}>{risk === 'safe' ? <ShieldCheck /> : <TriangleAlert />}{risk === 'safe' ? '安全' : risk === 'caution' ? '需核对' : '高风险'}</span>
}

interface PlanInspectorProps {
  plan: Recipe
  custom: boolean
  snapshot: RepoSnapshot
  issue: string
  selectedOperation: OperationId
  onSelectOperation: (operation: OperationId) => void
  onExecute: () => void
  onBrowse: () => void
  onCustomize: () => void
  onUpdateStep: (id: string, params: NonNullable<PlanStep['params']>) => void
  onRemoveStep: (index: number) => void
  onMoveStep: (index: number, direction: -1 | 1) => void
  busy: boolean
}

function StepParameters({ step, snapshot, busy, onChange }: {
  step: PlanStep
  snapshot: RepoSnapshot
  busy: boolean
  onChange: (params: NonNullable<PlanStep['params']>) => void
}) {
  const fields = operationPolicy(step.operation).fields
  const local = snapshot.branches.filter((branch) => !branch.remote)
  const params = step.params ?? {}
  return (
    <div className="step-parameters">
      {fields.includes('branch') && <label>{step.operation === 'switch' ? '切换到分支' : '新分支名称'}
        <input aria-label={step.operation === 'switch' ? '切换到分支' : '新分支名称'} disabled={busy} value={String(params.branch ?? '')} onChange={(event) => onChange({ branch: event.target.value })}
          list={step.operation === 'switch' ? `${step.id}-branches` : undefined} placeholder="输入分支名" />
        {step.operation === 'switch' && <datalist id={`${step.id}-branches`}>{local.map((branch) => <option key={branch.name} value={branch.name} />)}</datalist>}
      </label>}
      {fields.includes('target') && <label>目标提交或引用
        <input aria-label="目标提交或引用" disabled={busy} value={String(params.target ?? '')} onChange={(event) => onChange({ target: event.target.value })}
          list={`${step.id}-targets`} placeholder="选择分支或输入提交哈希" />
        <datalist id={`${step.id}-targets`}>
          {snapshot.branches.map((branch) => <option key={`${branch.remote}-${branch.name}`} value={branch.name} />)}
          {snapshot.commits.slice(0, 15).map((commit) => <option key={commit.hash} value={commit.shortHash}>{commit.message}</option>)}
        </datalist>
      </label>}
      {fields.includes('message') && <label>{step.operation === 'commit' ? '提交说明' : '暂存说明'}
        <input disabled={busy} value={String(params.message ?? '')} onChange={(event) => onChange({ message: event.target.value })}
          maxLength={180} placeholder={step.operation === 'commit' ? '说明这次提交修改了什么' : '为暂存现场命名'} />
      </label>}
      {fields.includes('stagedOnly') && <label>提交范围
        <select aria-label="提交范围" disabled={busy} value={params.stagedOnly ? 'staged' : 'all'} onChange={(event) => onChange({ stagedOnly: event.target.value === 'staged' })}>
          <option value="staged">仅已暂存文件</option><option value="all">全部变更</option>
        </select>
      </label>}
      {fields.includes('remote') && <label>远程
        <select aria-label="远程" disabled={busy} value={String(params.remote ?? '')} onChange={(event) => onChange({ remote: event.target.value })}>
          <option value="">{snapshot.remotes.length ? '自动选择上游或默认远程' : '尚未配置远程'}</option>
          {snapshot.remotes.map((remote) => <option key={remote.name} value={remote.name}>{remote.name}</option>)}
        </select>
      </label>}
      {fields.includes('forceWithLease') && <label className="inline-parameter">
        <input type="checkbox" disabled={busy} checked={params.forceWithLease === true} onChange={(event) => onChange({ forceWithLease: event.target.checked })} />
        使用带租约的强制推送
      </label>}
      {fields.includes('mainline') && <label>主线父提交序号（合并提交）
        <input type="number" min={1} max={32} disabled={busy} value={params.mainline === undefined || params.mainline === '' ? '' : Number(params.mainline)}
          onChange={(event) => onChange({ mainline: event.target.value ? Number(event.target.value) : '' })} placeholder="普通提交可留空" />
      </label>}
    </div>
  )
}

export function PlanInspector(props: PlanInspectorProps) {
  const {
    plan, custom, snapshot, issue, selectedOperation, onSelectOperation, onExecute, onBrowse, onCustomize,
    onRemoveStep, onMoveStep, onUpdateStep, busy,
  } = props
  const { steps } = plan
  const { bindPreview, openPreview } = useOperationPreview()
  const affects = [...new Set(steps.flatMap((step) => operationMap[step.operation].affects))].slice(0, 6)

  return (
    <aside className="plan-inspector" aria-label="操作组合核对面板">
      <div className="inspector-heading">
        <div>
          <h2>{plan.title}</h2>
        </div>
        {steps.length > 0 && <RiskBadge risk={plan.risk} />}
      </div>
      {plan.description && <p className="inspector-description">{plan.description}</p>}
      {plan.context && <div className="context-line"><Check />{plan.context}</div>}

      <div className="plan-section-title"><span>执行序列</span><small>{steps.length} 步 · 依次执行</small></div>
      <div className="plan-steps">
        {steps.map((step, index) => (
            <div className={`plan-step ${selectedOperation === step.operation ? 'is-selected' : ''}`} key={step.id}>
              <button type="button" className="plan-step-main" {...bindPreview(step.operation)} onClick={() => onSelectOperation(step.operation)}>
                <span className="step-index">{index + 1}</span>
                <span className="step-copy">
                  <strong>{step.title}</strong>
                  <code title={step.command}>{step.command}</code>
                  <small>{step.explanation}</small>
                </span>
                <ChevronRight className="step-chevron" />
              </button>
              {operationPolicy(step.operation).fields.length > 0 && <StepParameters step={step} snapshot={snapshot} busy={busy} onChange={(params) => onUpdateStep(step.id, params)} />}
              <div className="step-actions">
                <button type="button" onClick={() => openPreview(step.operation)} aria-label={`查看${step.title}的 3D 演示`} title="查看 3D 演示"><Box /></button>
                {custom && <button type="button" disabled={busy || index === 0} onClick={() => onMoveStep(index, -1)} aria-label="上移步骤"><ArrowUp /></button>}
                {custom && <button type="button" disabled={busy || index === steps.length - 1} onClick={() => onMoveStep(index, 1)} aria-label="下移步骤"><ArrowDown /></button>}
                {custom && <button type="button" disabled={busy} className="danger-action" onClick={() => onRemoveStep(index)} aria-label={`移除${step.title}`}><Trash2 /></button>}
              </div>
            </div>
        ))}
        {steps.length === 0 && <button type="button" className="empty-plan" onClick={onBrowse}><Plus />从操作库添加步骤</button>}
      </div>

      {affects.length > 0 && <div className="outcome-panel">
        <span>影响范围</span>
        {plan.outcome && <p>{plan.outcome}</p>}
        <div className="affect-tags">{affects.map((affect) => <span key={affect}>{affect}</span>)}</div>
      </div>}

      {issue && <p className="form-error" role="alert">{issue}</p>}
      {steps.length > 0 && <div className="inspector-actions">
        {!custom && <button type="button" className="secondary-button" disabled={busy} onClick={onCustomize}><Pencil />调整步骤</button>}
        <button type="button" className="primary-button execute-button" disabled={busy} onClick={onExecute}>
          <Play />{snapshot.isDemo ? '演示执行组合' : plan.risk === 'safe' ? '执行组合' : '核对并执行'}
        </button>
      </div>}
      {steps.some((step) => operationPolicy(step.operation).changesWorktree) && snapshot.head && <div className="rollback-note"><ShieldCheck /><span>{plan.rollback}</span></div>}
    </aside>
  )
}
