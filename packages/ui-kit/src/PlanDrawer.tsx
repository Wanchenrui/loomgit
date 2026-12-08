import { lazy, Suspense, useEffect, useState } from 'react'
import { ArrowDown, ArrowUp, Plus, Trash2, X } from 'lucide-react'
import { MAX_PLAN_STEPS, operationPolicy, previewStep, stepRisk, validatePlan } from './plan.mjs'
import type { DraftStep, OperationId, PlanStep } from './types'
import { checkoutFor, errorMessage, protectionDetail, type ProtectionCheck, type WorkbenchClient, type Basket, type Checkout, type Snapshot } from './types'

const Sandbox = lazy(() => import('./Sandbox'))
const labels: Record<OperationId, string> = {
  fetch: '获取远程更新', pull: '快进拉取', push: '推送分支', commit: '提交改动',
  branch: '创建并切换分支', switch: '切换分支', merge: '合并分支', rebase: '变基',
  'cherry-pick': '拣选提交', stash: '搁置工作区', 'stash-pop': '恢复栈顶搁置',
  'reset-soft': '软重置', 'reset-hard': '硬重置', revert: '反做提交', recovery: '创建恢复分支', reflog: '读取引用日志',
}
const fields: Record<string, string> = {amend:'Amend · 修正上次提交', signoff:'Sign-off · 添加签署行',changeId:'添加 Gerrit Change-Id',gpgSign:'使用 Git 配置的 GPG / SSH 签名',message: '说明', branch: '分支名', remote: '远端', target: '目标提交或引用', mainline: '主线父提交（可选）', stagedOnly: '仅提交已暂存文件', forceWithLease: '使用已核对的租约推送'}
let sequence = 0
function step(operation: OperationId): PlanStep {
  return { id: 'step-' + ++sequence, operation, title: labels[operation], explanation: '', command: '',
    params: operation === 'commit' ? {message: '', stagedOnly: true} : {} }
}
export type PlanMode = 'compose' | 'commit' | 'publish'
export interface PlanInput { title: string; steps: PlanStep[]; confirmations: {rewrite: boolean; destructive: boolean}; expected: Checkout }

export function PlanDrawer({repo, client, draft, mode, busy, baskets, progress, onRun, onClose}: {draft?: DraftStep[]; repo: Snapshot; client: WorkbenchClient; baskets:Basket[]; progress:string[]; mode: PlanMode; busy: boolean; onRun: (plan: PlanInput) => void; onClose: () => void}) {
  const [steps, setSteps] = useState<PlanStep[]>(() => draft ? draft.map(s => ({...step(s.operation), params: s.params})) : mode === 'publish' ? [
    {...step('pull'), params: {skipWithoutUpstream: true}}, step('push')
  ] : [step(mode === 'commit' ? 'commit' : 'fetch')])
  const [next, setNext] = useState<OperationId>('push')
  const [confirmed, setConfirmed] = useState(false)
  const [showPreview, setShowPreview] = useState(Boolean(draft))
  function update(nextSteps: PlanStep[]) { setConfirmed(false); setSteps(nextSteps) }
  function setParam(id: string, key: string, value: string | boolean | number) {
    update(steps.map((s) => s.id === id ? {...s, params: {...s.params, [key]: value}} : s))
  }
  function move(index: number, delta: number) {
    const list = [...steps]
    const moved = list.splice(index, 1)[0]
    list.splice(index + delta, 0, moved)
    update(list)
  }
  const firstDanger = steps.find((s) => stepRisk(s) === 'danger')
  const danger = Boolean(firstDanger)
  const title = mode === 'commit' ? '提交改动' : mode === 'publish' ? '同步发布' : '操作组合'
  const invalid = validatePlan(steps)
  let currentBranch = repo.currentBranch
  let upstream = repo.upstream
  const targets = new Map<string, {branch: string; remote: string}>()
  const commands = steps.map((s) => {
    const remote = String(s.params?.remote || (upstream?.remote !== '.' && upstream?.remote) || repo.defaultRemote || '')
    const tracked = upstream?.remote === remote ? upstream : undefined
    if (s.operation === 'push' || s.operation === 'merge') {
      const branch = s.operation === 'push' && tracked ? tracked.ref.replace(/^refs\/heads\//, '') : currentBranch
      const url = repo.remotes.find(item => item.name === remote)?.url || ''
      if (/^(https?:\/\/|ssh:\/\/|(?:[^@/\\]+@)?[\w.-]+:(?![\\/]))/i.test(url)) targets.set(remote + ':' + branch, {remote, branch})
    }
    const command = previewStep(s, { remote, pushRef: tracked?.ref || 'refs/heads/' + currentBranch, pullRef: upstream?.ref, lease: tracked?.head, setUpstream: !upstream })
    if (s.operation === 'switch' || s.operation === 'branch') {
      currentBranch = String(s.params?.branch ?? '')
      upstream = s.operation === 'switch' ? repo.branches.find((branch) => !branch.remote && branch.name === currentBranch)?.upstream : undefined
    }
    return command
  })
  const targetKey = JSON.stringify([...targets.values()])
  const [protection, setProtection] = useState<{key: string; messages: string[]; denied: boolean}>()
  useEffect(() => {
    if (targetKey === '[]') return
    let active = true
    const timer = setTimeout(async () => {
      const messages: string[] = []
      let denied = false
      for (const target of JSON.parse(targetKey) as {remote: string; branch: string}[]) {
        try {
          const data = await client.request<{allowed: boolean; checks: ProtectionCheck[]; tlsVerifyDisabled: boolean}>('forge.preflight', {repoPath: repo.path, ...target})
          denied ||= !data.allowed
          messages.push(target.branch + (data.allowed ? '：预检通过' : '：分支保护阻止此操作'))
          for (const check of data.checks) messages.push(check.name + '：' + protectionDetail(check))
          if (data.tlsVerifyDisabled) messages.push('当前远端已关闭 TLS 证书校验')
        } catch (e) { messages.push(target.branch + '：无法读取保护规则。' + errorMessage(e)) }
      }
      if (active) setProtection({key: targetKey, messages, denied})
    }, 220)
    return () => { active = false; clearTimeout(timer) }
  }, [client, repo.path, targetKey])
  const protectionPending = targetKey !== '[]' && protection?.key !== targetKey
  return <aside className="lg-drawer" aria-label={title}>
    <header><h2>{title}</h2><button type="button" aria-label="关闭抽屉" onClick={onClose}><X/></button></header>
    <div className="lg-drawer-body">
      <p className="lg-review-head">已核对 <code>{repo.currentBranch} · {repo.head.slice(0, 8) || '尚无提交'}</code></p>
      {steps.map((s, index) => <fieldset className="lg-step" key={s.id} disabled={busy}>
        <legend>{index + 1}. {labels[s.operation]}</legend>
        {operationPolicy(s.operation).fields.map((field) => {
          const value = s.params?.[field]
          if (field === 'message' && s.operation === 'commit') return <div key={field}>
            <label>提交说明<textarea rows={5} value={String(value ?? '')} placeholder="摘要，空一行后填写正文" onChange={e=>setParam(s.id,field,e.target.value)}/></label>
            <div className="lg-prefix">{['feat','fix','docs','refactor','test','chore'].map(type=><button key={type} type="button" onClick={()=>setParam(s.id,field,type+': '+String(value??'').replace(/^(feat|fix|docs|refactor|test|chore):\s*/,''))}>{type}</button>)}</div>
          </div>
          if (field === 'basketId') return <label key={field}>提交范围<select value={String(value??'')} onChange={e=>setParam(s.id,field,e.target.value)}><option value="">全部未锁定篮子</option>{baskets.filter(b=>!b.locked).map(b=><option key={b.id} value={b.id}>{b.name}</option>)}</select></label>
          if (['forceWithLease','stagedOnly','amend','signoff','changeId','gpgSign'].includes(field)) return <label className="lg-check" key={field}>
            <input type="checkbox" checked={value === true} onChange={(e) => setParam(s.id, field, e.target.checked)}/>{fields[field]}</label>
          return <label key={field}>{fields[field]}
            <input value={String(value ?? '')} type={field === 'mainline' ? 'number' : 'text'} min={field === 'mainline' ? 1 : undefined}
              placeholder={field === 'remote' ? repo.defaultRemote || '默认远程' : undefined} maxLength={field === 'message' ? 180 : 240}
              onChange={(e) => setParam(s.id, field, field === 'mainline' && e.target.value ? Number(e.target.value) : e.target.value)}/>
          </label>
        })}
        <code className="lg-command">{commands[index]}</code>
        {mode === 'compose' && <div className="lg-step-controls">
          <button aria-label={'上移第 ' + (index + 1) + ' 步'} disabled={!index} onClick={() => move(index, -1)}><ArrowUp/></button>
          <button aria-label={'下移第 ' + (index + 1) + ' 步'} disabled={index + 1 === steps.length} onClick={() => move(index, 1)}><ArrowDown/></button>
          <button aria-label={'删除第 ' + (index + 1) + ' 步'} onClick={() => update(steps.filter((entry) => s.id !== entry.id))}><Trash2/></button>
        </div>}
      </fieldset>)}
      {mode === 'compose' && <div className="lg-add-step"><select aria-label="待添加的操作" value={next} disabled={busy} onChange={(e) => setNext(e.target.value as OperationId)}>
        {Object.entries(labels).map(([id, name]) => <option key={id} value={id}>{name}</option>)}</select>
        <button disabled={busy || steps.length >= MAX_PLAN_STEPS} onClick={() => update([...steps, step(next)])}><Plus/>添加步骤</button></div>}
      {repo.head && <button className="lg-disclosure" onClick={() => setShowPreview(!showPreview)} aria-expanded={showPreview || danger}>查看当前拓扑</button>}
      {(danger || showPreview) && repo.head && <Suspense fallback={<p>正在加载提交拓扑…</p>}><Sandbox repo={repo} step={firstDanger}/></Suspense>}
      {danger && <label className="lg-check lg-warning"><input type="checkbox" checked={confirmed} disabled={busy} onChange={(e) => setConfirmed(e.target.checked)}/>我已核对目标、提交和上述命令</label>}
      {targetKey !== '[]' && <section className="lg-protection" aria-label="分支保护预检" aria-live="polite"><h3>分支保护预检</h3>
        {protectionPending ? <p className="lg-note">正在核对远端规则…</p> : protection?.messages.map((message, i) => <p key={i}>{message}</p>)}</section>}
      {progress.length > 0 && <pre className="lg-raw" role="log" aria-label="Git Hooks 输出">{progress.join('\n')}</pre>}
      {mode === 'publish' && <p className="lg-note">已有上游时先快进拉取，再将当前分支推送到远端。</p>}
    </div>
    <footer>{invalid && <p>{invalid}</p>}<button className="lg-primary" disabled={busy || Boolean(invalid) || (danger && !confirmed) || protectionPending || (targetKey !== '[]' && protection?.denied)}
      onClick={() => onRun({title, steps: steps.map((s, i) => ({...s, command: commands[i]})), confirmations: {rewrite: confirmed, destructive: confirmed}, expected: checkoutFor(repo)})}>执行{title}</button></footer>
  </aside>
}
