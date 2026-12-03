import { useCallback, useEffect, useRef, useState } from 'react'
import { GitPullRequest, RefreshCw } from 'lucide-react'
import { ForgeReview, type RequestDetail } from './ForgeReview'
import { errorMessage, type Snapshot, type WorkbenchClient, type WriteAction } from './types'
import './forge.css'

type Provider = 'github' | 'gitlab'
export interface ForgeRequest {
  id: number; title: string; body: string; head: string; base: string; sha: string; state: string; draft: boolean; ci?: string
}
export interface BranchRequest {repoPath: string; remote: string; provider: Provider; id: number; head: string; ci?: string}
interface Status {
  provider?: Provider; host: string; project: string; authenticated: boolean; tlsVerifyDisabled: boolean
  caInfo?: string; branch?: string; base?: string; stackBase?: string; stack?: string[]; template?: string; reviewers?: string[]
}
interface Pairing {deviceCode: string; userCode: string; verificationUri: string; interval: number; expiresIn: number}
export type ForgeCall = <T>(operation: string, params?: Record<string, unknown>) => Promise<T>
export type ForgeAction = (work: () => Promise<void>) => Promise<void>
type Props = {
  repo: Snapshot; client: WorkbenchClient; write: WriteAction; busy: boolean
  onBranchRequest: (request?: BranchRequest) => void; openRequest?: BranchRequest
}

function Connection({status, call, act, reload}: {status?: Status; call: ForgeCall; act: ForgeAction; reload: () => Promise<void>}) {
  const [pairing, setPairing] = useState<Pairing>()
  const [clientId, setClientId] = useState('')
  const [deviceStatus, setDeviceStatus] = useState('')
  return <details className="lg-forge-block" open={!status?.authenticated}>
    <summary>连接与凭据{status && ' / ' + (status.authenticated ? '已连接' : '未登录')}</summary>
    <form onSubmit={e => {
      e.preventDefault()
      const provider = new FormData(e.currentTarget).get('provider')
      void act(async () => { await call('configureHost', {provider}); setPairing(undefined); await reload() })
    }}>
      <label>当前远端的平台<select key={status?.provider} name="provider" defaultValue={status?.provider || 'github'}>
        <option value="github">GitHub / GHES</option><option value="gitlab">GitLab CE / EE</option></select></label>
      <button>保存域名映射</button>
    </form>
    {status?.caInfo && <p>企业根证书 <code>{status.caInfo}</code></p>}
    {status && !status.caInfo && <p className="lg-note">使用系统信任的根证书。</p>}
    {status?.authenticated ? <button onClick={() => void act(async () => { await call('authLogout'); setPairing(undefined); await reload() })}>退出当前远端</button> : <>
      <form onSubmit={e => {
        e.preventDefault()
        const field = e.currentTarget.elements.namedItem('token') as HTMLInputElement
        const token = field.value
        field.value = ''
        void act(async () => { await call('authSave', {token}); await reload() })
      }}><label>访问令牌<input name="token" type="password" required autoComplete="off" spellCheck={false}/></label><button>加密保存并连接</button></form>
      {status?.provider === 'github' && <form onSubmit={e => {
        e.preventDefault()
        void act(async () => { setPairing(await call<Pairing>('authStart', {clientId})); setDeviceStatus('') })
      }}><label>OAuth Client ID<input value={clientId} required onChange={e => { setClientId(e.target.value); setPairing(undefined) }}/></label><button>设备配对</button></form>}
      {pairing && <div aria-live="polite"><p>在 <code>{pairing.verificationUri}</code> 输入 <strong>{pairing.userCode}</strong></p>
        <button onClick={() => void act(async () => {
          const result = await call<{authenticated: boolean; pending: boolean}>('authPoll', {clientId, deviceCode: pairing.deviceCode})
          if (result.authenticated) { setPairing(undefined); await reload() }
          else setDeviceStatus(result.pending ? '等待浏览器授权' : '尚未完成配对')
        })}>检查配对状态</button> {deviceStatus}</div>}
    </>}
  </details>
}

function Draft({status, repo, call, act, created}: {status: Status; repo: Snapshot; call: ForgeCall; act: ForgeAction; created: (id: number) => Promise<void>}) {
  const [head, setHead] = useState(status.branch || repo.currentBranch)
  const [base, setBase] = useState(status.base || '')
  return <details className="lg-forge-block"><summary>创建评审请求</summary>
    <form className="lg-forge-draft" onSubmit={e => {
      e.preventDefault()
      const fields = new FormData(e.currentTarget)
      void act(async () => {
        const result = await call<ForgeRequest>('createRequest', {head, base, title: fields.get('title'), body: fields.get('body'),
          draft: fields.has('draft'), squash: fields.has('squash'), removeSourceBranch: fields.has('removeSourceBranch')})
        await created(result.id)
      })
    }}>
      <label>源分支<input list="lg-forge-branches" required value={head} onChange={e => setHead(e.target.value)}/></label>
      <label>目标分支<input list="lg-forge-branches" required value={base} onChange={e => setBase(e.target.value)}/></label>
      <datalist id="lg-forge-branches">{repo.branches.filter(b => !b.remote).map(b => <option key={b.name} value={b.name}/>)}</datalist>
      <label className="full">标题<input name="title" required/></label>
      <label className="full">说明<textarea rows={6} name="body" defaultValue={status.template || ''}/></label>
      {status.reviewers?.length ? <p className="full">CODEOWNERS 推荐评审人 {status.reviewers.join('，')}</p> : null}
      <label className="lg-check"><input name="draft" type="checkbox"/>草稿</label>
      {status.provider === 'gitlab' && <><label className="lg-check"><input name="squash" type="checkbox"/>合并时压缩提交</label>
        <label className="lg-check"><input name="removeSourceBranch" type="checkbox"/>合并后删除源分支</label></>}
      <div className="full"><button className="lg-primary">创建 {status.provider === 'gitlab' ? 'MR' : 'PR'}</button></div>
    </form>
  </details>
}

export function ForgeStudio(props: Props) {
  const {repo, openRequest} = props
  const [remote, setRemote] = useState(openRequest?.remote || repo.defaultRemote || repo.remotes[0]?.name || '')
  return <section className="lg-forge"><header className="lg-canvas-title"><h2>评审与流水线</h2>
    {repo.remotes.length > 0 && <label>远端 <select aria-label="协同远端" value={remote} onChange={e => setRemote(e.target.value)}>
      {repo.remotes.map(r => <option key={r.name}>{r.name}</option>)}</select></label>}</header>
    {remote ? <RemoteForge key={remote} {...props} remote={remote}/> : <p className="lg-note">为仓库添加 GitHub 或 GitLab 远端后，即可查看评审和流水线。</p>}
  </section>
}

function RemoteForge({repo, client, write, busy, remote, onBranchRequest, openRequest}: Props & {remote: string}) {
  const [status, setStatus] = useState<Status>()
  const [requests, setRequests] = useState<ForgeRequest[]>()
  const [nextPage, setNextPage] = useState<number>()
  const [filter, setFilter] = useState('open')
  const [detail, setDetail] = useState<RequestDetail>()
  const [pending, setPending] = useState(false)
  const [error, setError] = useState('')
  const mounted = useRef(false)
  const running = useRef(false)
  const call: ForgeCall = useCallback((op, params = {}) => client.request('forge.' + op, {repoPath: repo.path, remote, ...params}), [client, repo.path, remote])
  const act: ForgeAction = async work => {
    if (running.current) return
    running.current = true
    setError(''); setPending(true)
    try { await work() } catch (e) { if (mounted.current) setError(errorMessage(e)) }
    finally { running.current = false; if (mounted.current) setPending(false) }
  }
  const inspect = async (id: number) => { setDetail(await call<RequestDetail>('inspectRequest', {id})) }
  const reload = async () => { setStatus(await call<Status>('status')) }
  useEffect(() => {
    let current = true
    mounted.current = true
    call<Status>('status').then(s => { if (current) setStatus(s) }).catch(e => { if (current) setError(errorMessage(e)) })
    if (openRequest?.remote === remote) call<RequestDetail>('inspectRequest', {id: openRequest.id}).then(data => { if (current) setDetail(data) })
      .catch(e => { if (current) setError(errorMessage(e)) })
    return () => { current = false; mounted.current = false }
  }, [call, remote, openRequest])

  async function list(page = 1) {
    const data = await call<{requests: ForgeRequest[]; hasMore?: boolean}>('listRequests', {state: filter, page})
    setNextPage(data.hasMore ? page + 1 : undefined)
    setRequests(previous => page === 1 ? data.requests : [...(previous || []), ...data.requests.filter(r => !previous?.some(item => item.id === r.id))])
    const match = data.requests.find(r => r.head === repo.currentBranch)
    if (!mounted.current || !status?.provider) return
    if (!match) {
      if (page === 1 && filter === 'open') onBranchRequest(undefined)
      return
    }
    let ci = match.ci
    if (!ci || status.provider === 'github') {
      try {
        const result = await call<{pipelines: {status: string}[]; checks?: {status: string; conclusion?: string}[]}>('pipelines', {id: match.id})
        const checks = result.checks?.map(check => check.conclusion || check.status) || []
        ci = checks.find(s => ['failure','timed_out','cancelled','action_required'].includes(s))
          || checks.find(s => ['in_progress','queued','pending'].includes(s))
          || result.pipelines[0]?.status || checks[0]
      } catch (e) {
        ci = undefined
        if (mounted.current) setError('无法读取当前分支的 CI 状态。' + errorMessage(e))
      }
    }
    if (mounted.current) onBranchRequest({repoPath: repo.path, remote, provider: status.provider, id: match.id, head: match.head, ci})
  }
  const created = async (id: number) => { await list(); await inspect(id) }
  return <>
    {error && <p role="alert" className="lg-warning">{error}</p>}
    {status?.tlsVerifyDisabled && <p role="status" className="lg-warning">此远端已关闭 TLS 证书校验。请核对 Git 的 http.sslVerify 配置。</p>}
    {status?.host && <p className="lg-forge-origin"><code>{status.host}/{status.project}</code></p>}
    <fieldset className="lg-forge-actions" disabled={pending || busy} aria-busy={pending}>
      <Connection status={status} call={call} act={act} reload={reload}/>
      {status?.provider && <Draft key={status.provider + ':' + (status.base || '')} repo={repo} status={status} call={call} act={act} created={created}/>}
      {status?.provider === 'github' && <details className="lg-forge-block"><summary>同步堆叠 PR</summary>
        <form onSubmit={e => {
          e.preventDefault()
          const fields = new FormData(e.currentTarget)
          const branches = String(fields.get('branches')).split(/\r?\n/).map(b => b.trim()).filter(Boolean)
          void act(async () => { await call('syncStack', {branches, base: fields.get('base')}); await list() })
        }}><label>基准分支<input name="base" required defaultValue={status.stackBase || status.base}/></label>
          <label>从栈底到栈顶，每行一个分支<textarea name="branches" rows={3} required defaultValue={status.stack?.join('\n')}/></label><button>同步分支链</button></form></details>}
      <div className="lg-forge-toolbar"><h3>评审请求</h3><select aria-label="评审状态" value={filter} onChange={e => {setFilter(e.target.value); setRequests(undefined); setNextPage(undefined)}}>
        <option value="open">进行中</option><option value="closed">已关闭</option><option value="all">全部</option></select>
        <button onClick={() => void act(list)}><RefreshCw/>{requests ? '刷新请求' : '加载请求'}</button></div>
      <div className="lg-forge-requests">{requests?.map(r => <button key={r.id} aria-pressed={detail?.request.id === r.id} onClick={() => void act(() => inspect(r.id))}>
        <GitPullRequest/><code>{status?.provider === 'gitlab' ? '!' : '#'}{r.id}</code><strong>{r.title}</strong>{r.draft && <small>草稿</small>}
        {r.ci && <small>CI {r.ci}</small>}</button>)}</div>
      {nextPage && <button onClick={() => void act(() => list(nextPage))}>加载更多请求</button>}
      {requests?.length === 0 && <p className="lg-note">没有符合此状态的评审请求。</p>}
      {detail && <ForgeReview key={detail.request.id} detail={detail} provider={status?.provider || 'github'} repo={repo} call={call} act={act}
        refresh={() => inspect(detail.request.id)} write={write}/>}
    </fieldset>
    {pending && <p role="status" className="lg-note">正在处理远端请求…</p>}
  </>
}
