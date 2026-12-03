import { useState } from 'react'
import type { ForgeAction, ForgeCall, ForgeRequest } from './ForgeStudio'
import { protectionDetail, type ProtectionCheck, type Snapshot, type WriteAction } from './types'

type Note = {id: string | number; body: string; path?: string; line?: number; oldLine?: number; startLine?: number; sha?: string; author: string; suggestion?: string}
type Thread = {id: string; resolvable?: boolean; resolved: boolean; notes: Note[]}
type File = {path: string; oldPath?: string; patch: string}
type Approval = {required: number; remaining: number; approvedBy: string[]; rules: {name: string; required: number; remaining: number}[]}
export interface RequestDetail {
  request: ForgeRequest; threads: Thread[]; files: File[]; approvals?: Approval; blockingDiscussionsResolved?: boolean
}
type Job = {id: number; name: string; status: string}
type Pipeline = {id: number; name: string; status: string; stages: {name: string; jobs: Job[]}[]}
type Protection = {allowed: boolean; checks: ProtectionCheck[]; tlsVerifyDisabled: boolean}
type Props = {
  detail: RequestDetail; provider: 'github' | 'gitlab'; repo: Snapshot; call: ForgeCall; act: ForgeAction
  refresh: () => Promise<void>; write: WriteAction
}
type Anchor = {path: string; oldPath?: string; line?: number; oldLine?: number}

function PatchLines({file, select}: {file: File; select: (anchor: Anchor) => void}) {
  let before = 0
  let after = 0
  let inHunk = false
  return <div className="lg-review-patch" aria-label={'差异 ' + file.path}>{file.patch.split('\n').map((line, index) => {
    const hunk = /^@@ -(\d+)(?:,\d+)? \+(\d+)(?:,\d+)? @@/.exec(line)
    if (hunk) {
      before = Number(hunk[1]); after = Number(hunk[2]); inHunk = true
    }
    const kind = inHunk ? line.charAt(0) : ''
    const oldLine = kind === '-' || kind === ' ' ? before++ : undefined
    const newLine = kind === '+' || kind === ' ' ? after++ : undefined
    return <div key={index} data-kind={kind}>
      {oldLine || newLine ? <button aria-label={'评论' + (newLine ? '新' : '旧') + '行 ' + (newLine || oldLine)}
        onClick={() => select(newLine ? {path: file.path, oldPath: file.oldPath, line: newLine} : {path: file.path, oldPath: file.oldPath, oldLine})}>
        <span>{oldLine}</span><span>{newLine}</span></button> : <span/>}<code>{line}</code>
    </div>
  })}</div>
}

function Jobs({id, call, act}: {id: number; call: ForgeCall; act: ForgeAction}) {
  const [pipelines, setPipelines] = useState<Pipeline[]>()
  const [log, setLog] = useState<{job: number; text: string}>()
  async function load() { setPipelines((await call<{pipelines: Pipeline[]}>('pipelines', {id})).pipelines) }
  return <section className="lg-forge-block"><div className="lg-forge-toolbar"><h3>CI 流水线</h3>
    <button onClick={() => void act(load)}>{pipelines ? '刷新流水线' : '查看流水线'}</button></div>
    {pipelines?.length === 0 && <p className="lg-note">此请求没有流水线记录。</p>}
    {pipelines?.map(p => <details key={p.id} className="lg-pipeline" open><summary>{p.name || 'Pipeline #' + p.id} / {p.status}</summary>
      {p.stages.map(stage => <section key={stage.name}><h4>{stage.name}</h4>{stage.jobs.map(job => <div key={job.id}>
        <div className="lg-job"><strong>{job.name}</strong><code>{job.status}</code>
          {job.status === 'manual' && <button onClick={() => void act(async () => { await call('runJob', {job: job.id, run: p.id}); await load() })}>运行手动任务</button>}
          {['failed','failure','timed_out','cancelled','canceled'].includes(job.status) && <>
            <button onClick={() => void act(async () => { await call('retryJob', {job: job.id, run: p.id}); await load() })}>重试任务</button>
            <button aria-expanded={log?.job === job.id} onClick={() => log?.job === job.id ? setLog(undefined) : void act(async () =>
              setLog({job: job.id, text: (await call<{log: string}>('jobLog', {job: job.id, run: p.id})).log}))}>失败日志</button></>}
        </div>{log?.job === job.id && <pre className="lg-raw" aria-label="任务日志">{log.text || '任务没有日志输出。'}</pre>}
      </div>)}</section>)}
    </details>)}
  </section>
}

export function ForgeReview({detail, repo, provider, call, act, refresh, write}: Props) {
  const {request, threads, files, approvals} = detail
  const {id, sha} = request
  const [anchor, setAnchor] = useState<Anchor>()
  const [comment, setComment] = useState('')
  const [protection, setProtection] = useState<Protection>()
  const [method, setMethod] = useState('merge')
  const [auto, setAuto] = useState(false)
  const [notice, setNotice] = useState('')
  const [path, setPath] = useState(repo.path.replace(/[\\/]+$/, '') + '-review-' + id)
  const prefix = provider === 'gitlab' ? '!' : '#'
  const update = (operation: string, params: Record<string, unknown>) => act(async () => {
    await call(operation, {id, ...params}); await refresh()
  })
  const preflight = async () => {
    const checks = await call<Protection>('preflight', {id, branch: request.base, sha, method, auto})
    setProtection(checks)
    return checks
  }
  function renderThread(thread: Thread) {
    return <article className="lg-thread" key={thread.id}>
      <header><strong>{thread.notes[0]?.path || '请求讨论'}{thread.notes[0]?.line ? ':' + thread.notes[0].line : ''}</strong>
        <small>{thread.resolved ? '已解决' : '未解决'}</small></header>
      {thread.notes.map(note => <div key={note.id}><small>{note.author}</small><p>{note.body}</p>
        {typeof note.suggestion === 'string' && note.path && note.line && <button onClick={() => void act(async () => {
          await call('applySuggestion', {id, path: note.path, line: note.line, startLine: note.startLine || note.line, sha: note.sha || sha, suggestion: note.suggestion})
          setNotice('建议已应用到工作区：' + note.path)
        })}>应用 Suggestion</button>}</div>)}
      <form onSubmit={e => {
        e.preventDefault()
        const input = e.currentTarget.elements.namedItem('reply') as HTMLInputElement
        const body = input.value
        void act(async () => { await call('comment', {id, thread: thread.id, body}); input.value = ''; await refresh() })
      }}><label>回复讨论<input name="reply" required/></label><button>回复</button>
        {thread.resolvable !== false && <button type="button" onClick={() => void update('resolveThread', {thread: thread.id, resolved: !thread.resolved})}>
          {thread.resolved ? '重新打开讨论' : '标记为已解决'}</button>}</form>
    </article>
  }
  return <section className="lg-review"><header><h3>{prefix}{id} {request.title}</h3>
    <p><code>{request.head} → {request.base}</code> / {request.state} / <code>{sha.slice(0, 10)}</code></p>
    {request.body && <p className="lg-review-body">{request.body}</p>}</header>
    <form onSubmit={e => {
      e.preventDefault()
      void act(async () => {
        const reviewed = await call<{ref: string; sha: string}>('checkoutRequest', {id, sha})
        if (reviewed.sha !== sha) throw Error('远端提交已更新，请重新打开评审。')
        await write('worktree.add', {path, revision: reviewed.sha, openInHost: true}, '检出评审工作树')
      })
    }}><label>评审工作树目录<input required value={path} onChange={e => setPath(e.target.value)}/></label><button>检出到新工作树审阅</button></form>
    {approvals && <section className="lg-forge-block"><h4>审批进度</h4><p>需要 {approvals.required} 人审批，剩余 {approvals.remaining} 人。</p>
      {approvals.approvedBy?.length > 0 && <p>已审批 {approvals.approvedBy.join('，')}</p>}
      {approvals.rules?.map(rule => <p key={rule.name}>{rule.name} / 还需 {rule.remaining} 人</p>)}</section>}
    {detail.blockingDiscussionsResolved === false && <p className="lg-warning">合并前需解决未完成的讨论。</p>}
    <section className="lg-forge-block"><h3>文件与行内讨论</h3>
      {files.map(file => <details key={file.path}><summary><code>{file.path}</code></summary>
        {file.patch ? <PatchLines file={file} select={setAnchor}/> : <p className="lg-note">远端未返回文本补丁。</p>}
        {threads.filter(t => t.notes[0]?.path === file.path).map(renderThread)}
      </details>)}
      {threads.filter(t => !files.some(f => f.path === t.notes[0]?.path)).map(renderThread)}
      <form onSubmit={e => {
        e.preventDefault()
        void act(async () => { await call('comment', {id, body: comment, sha, ...anchor}); setComment(''); setAnchor(undefined); await refresh() })
      }}><label>{anchor ? anchor.path + ' / ' + (anchor.line ? '新行 ' + anchor.line : '旧行 ' + anchor.oldLine) : '请求评论'}
        <textarea rows={2} value={comment} required onChange={e => setComment(e.target.value)}/></label>
        <button>{anchor ? '提交行内评论' : '发表评论'}</button>
        {anchor && <button type="button" onClick={() => setAnchor(undefined)}>取消行定位</button>}
      </form>
    </section>
    {notice && <p role="status">{notice}</p>}
    <form onSubmit={e => {
      e.preventDefault()
      const data = new FormData(e.currentTarget)
      void update('review', {event: data.get('event'), body: data.get('body'), sha})
    }}><label>评审结论<select name="event"><option value="APPROVE">批准</option>
        {provider === 'github' && <><option value="REQUEST_CHANGES">请求修改</option><option value="COMMENT">仅评述</option></>}
      </select></label><label>评审意见<input name="body"/></label><button>提交评审</button></form>
    <Jobs id={id} call={call} act={act}/>
    <details className="lg-forge-block"><summary>合并请求</summary>
      <p>目标分支 <code>{request.base}</code>，已核对提交 <code>{sha}</code></p>
      <div className="lg-forge-toolbar"><label>合并方式 <select value={method} onChange={e => setMethod(e.target.value)}>
        <option value="merge">Merge</option><option value="squash">Squash</option>{provider === 'github' && <option value="rebase">Rebase</option>}</select></label>
        {provider === 'gitlab' && <label className="lg-check"><input type="checkbox" checked={auto} onChange={e => setAuto(e.target.checked)}/>流水线成功后合并</label>}
        <button onClick={() => void act(async () => { await preflight() })}>核对分支保护</button></div>
      {protection && <div aria-live="polite"><strong>{protection.allowed ? '预检通过' : '当前不满足合并条件'}</strong>
        {protection.checks.map((check, i) => <p key={i}>{check.name} / {protectionDetail(check)}</p>)}</div>}
      <button className="lg-primary" onClick={() => void act(async () => {
        if (!(await preflight()).allowed) return
        await call('mergeRequest', {id, sha, method, auto}); await refresh()
      })}>{auto ? '确认设置自动合并' : '确认合并'}</button>
    </details>
  </section>
}
