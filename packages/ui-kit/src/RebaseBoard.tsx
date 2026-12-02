import { useEffect, useRef, useState } from 'react'
import { ArrowDown, ArrowUp, GitPullRequest, GripVertical } from 'lucide-react'
import { errorMessage, type Snapshot, type WorkbenchClient, type WriteAction } from './types'
import './rebase.css'

type Action = 'pick' | 'reword' | 'edit' | 'squash' | 'fixup' | 'drop'
interface Step { hash: string; action: Action; message: string }
interface Preview { base: string; tipBranch: string; refs: Record<string, string>; steps: Step[]; previewKey: string }
interface Props { repo: Snapshot; client: WorkbenchClient; busy: boolean; write: WriteAction; selected?: string }
interface Hunk { hunkIndex: number; lines: {lineIndex: number; kind: 'add'|'delete'|'context'; text: string}[] }
const actions: Record<Action, string> = {pick:'保留', reword:'改说明', edit:'暂停编辑', squash:'合并说明', fixup:'并入前项', drop:'移除'}

function ExtractPatch({repo, client, busy, write, selected}: Props) {
  const hash = selected || repo.head
  const [files, setFiles] = useState<string[]>([])
  const [path, setPath] = useState('')
  const [hunks, setHunks] = useState<Hunk[]>([])
  const [index, setIndex] = useState(0)
  const [rows, setRows] = useState<number[]>([])
  const [destination, setDestination] = useState('worktree')
  const [message, setMessage] = useState('')
  const [error, setError] = useState('')

  useEffect(() => {
    let live = true
    setPath(''); setFiles([]); setHunks([]); setError('')
    void client.request<{files: {path: string}[]}>('repository.diff', {repoPath: repo.path, request: {kind: 'commit-files', hash}})
      .then(result => { if (live) { const list = result.files.map(f => f.path); setFiles(list); setPath(list[0] || '') } })
      .catch(e => { if (live) setError(errorMessage(e)) })
    return () => { live = false }
  }, [client, repo.path, hash])
  useEffect(() => {
    let live = true
    setHunks([]); setIndex(0); setRows([])
    if (path) {
      setError('')
      void client.request<{hunks: Hunk[]}>('commit.extractPatch', {repoPath: repo.path, hash, path, preview: true})
        .then(result => { if (live) setHunks(result.hunks) }).catch(e => { if (live) setError(errorMessage(e)) })
    }
    return () => { live = false }
  }, [client, repo.path, hash, path])
  const hunk = hunks[index]
  return <div className="lg-extract">
    <div className="lg-rewrite-controls"><code>{hash.slice(0, 10)}</code>
      <label>文件<select value={path} onChange={e => setPath(e.target.value)}>{files.map(f => <option key={f}>{f}</option>)}</select></label>
      {!!hunks.length && <label>差异块<select value={index} onChange={e => {setIndex(+e.target.value); setRows([])}}>{hunks.map(h => <option key={h.hunkIndex} value={h.hunkIndex}>{h.hunkIndex + 1} / {hunks.length}</option>)}</select></label>}
    </div>
    {error && <p className="lg-warning" role="alert">{error}</p>}
    {hunk && <><div className="lg-extract-lines" aria-label="选择变更行">{hunk.lines.map(l => <label key={l.lineIndex}>
      {l.kind !== 'context' ? <input type="checkbox" aria-label={'选择变更行 ' + (l.lineIndex + 1)} checked={rows.includes(l.lineIndex)}
        onChange={e => setRows(e.target.checked ? [...rows, l.lineIndex] : rows.filter(i => i !== l.lineIndex))}/> : <span/>}
      <code>{l.kind === 'add' ? '+' : l.kind === 'delete' ? '−' : ' '} {l.text}</code></label>)}</div>
      <div className="lg-rewrite-controls"><label>拆至<select value={destination} onChange={e => setDestination(e.target.value)}>
        <option value="worktree">工作区</option><option value="commit">独立提交</option></select></label>
        {destination === 'commit' && <input aria-label="新提交说明" placeholder="新提交说明" value={message} onChange={e => setMessage(e.target.value)}/>}
        <button disabled={busy || destination === 'commit' && !message.trim()} onClick={() => void write('commit.extractPatch',
          {hash, path, destination, message, selection: {hunkIndex: index, ...(rows.length ? {lineIndices: rows} : {})}}, '拆分历史补丁')}>
          {rows.length ? '拆出选中 ' + rows.length + ' 行' : '拆出整块'}</button>
      </div></>}
  </div>
}

export function RebaseBoard(props: Props) {
  const {repo, client, busy, write, selected} = props
  const [open, setOpen] = useState(false)
  const [extract, setExtract] = useState(false)
  const [baseInput, setBaseInput] = useState('')
  const [base, setBase] = useState('')
  const [plan, setPlan] = useState<Preview>()
  const [steps, setSteps] = useState<Step[]>([])
  const [error, setError] = useState('')
  const [drag, setDrag] = useState('')
  const [revision, setRevision] = useState(0)
  const staged = repo.files.some(f => ![' ', '?', '.', ''].includes(f.index))
  const absorb = useRef(() => {})
  absorb.current = () => { if (!busy && staged) void write('rebase.absorb', {...(base ? {base} : {})}, 'Smart Absorb') }
  useEffect(() => {
    const handle = (event: KeyboardEvent) => {
      if (event.defaultPrevented || event.repeat || event.key.toLowerCase() !== 'f' || event.ctrlKey || event.metaKey || event.altKey) return
      if (event.target instanceof Element && event.target.closest('input, textarea, select, [contenteditable=true], [role=dialog], .lg-drawer')) return
      event.preventDefault(); absorb.current()
    }
    window.addEventListener('keydown', handle)
    return () => window.removeEventListener('keydown', handle)
  }, [])
  useEffect(() => {
    let live = true
    setPlan(undefined); setSteps([]); setError('')
    if (open) void client.request<Preview>('rebase.preview', {repoPath: repo.path, ...(base ? {base} : {})})
      .then(result => { if (live) { setPlan(result); setSteps(result.steps) } })
      .catch(e => { if (live) setError(errorMessage(e)) })
    return () => { live = false }
  }, [client, repo.path, repo.head, repo.currentBranch, base, open, revision])
  function move(from: number, to: number) {
    if (from < 0 || to < 0 || from >= steps.length || to >= steps.length) return
    const next = [...steps]; next.splice(to, 0, next.splice(from, 1)[0]); setSteps(next)
  }
  function update(i: number, changes: Partial<Step>) {
    setSteps(steps.map((s, index) => index === i ? {...s, ...changes} : s))
  }
  return <section className="lg-rewrite" aria-label="历史改写">
    <div className="lg-rewrite-controls"><button aria-expanded={open} onClick={() => setOpen(!open)}><GitPullRequest size={15}/>交互式变基</button>
      <button title={staged ? '将暂存块吸收到唯一的未推送祖先' : '请先暂存要吸收的修改'} disabled={busy || !staged} onClick={() => absorb.current()}>Smart Absorb <kbd>F</kbd></button>
      {selected && <button aria-expanded={extract} onClick={() => setExtract(!extract)}>拆分提交</button>}</div>
    {open && <><form className="lg-rewrite-controls" onSubmit={e => {e.preventDefault(); setBase(baseInput.trim()); setRevision(r => r + 1)}}>
      <label>基准<input value={baseInput} placeholder="自动选择共同祖先" onChange={e => setBaseInput(e.target.value)}/></label><button>预览</button></form>
      {error && <p className="lg-warning" role="alert">{error}</p>}
      {!plan && !error && <p className="lg-note" role="status">正在读取提交栈…</p>}
      {plan && <><p className="lg-note">基准 {plan.base.slice(0, 8) || '根提交之前'} · 栈顶 {plan.tipBranch} · 同步 {Object.keys(plan.refs).map(r => r.slice(11)).join('、') || '当前分支'}</p>
        <ol className="lg-rewrite-steps">{steps.map((s, i) => <li key={s.hash}
          onDragOver={e => { if (drag) e.preventDefault() }} onDrop={e => { e.preventDefault(); move(steps.findIndex(x => x.hash === drag), i); setDrag('') }}>
          <span className="lg-rewrite-grip" draggable={!busy} title="拖动调整顺序" onDragStart={() => setDrag(s.hash)} onDragEnd={() => setDrag('')}><GripVertical size={15}/></span>
          <code>{s.hash.slice(0, 8)}</code><select aria-label={'变基动作 ' + s.hash.slice(0, 8)} value={s.action} onChange={e => update(i, {action: e.target.value as Action})}>
            {Object.entries(actions).map(([a, label]) => <option key={a} value={a}>{a} · {label}</option>)}</select>
          <span>{s.message.split('\n')[0]}</span>
          <button aria-label={'上移 ' + s.hash.slice(0,8)} disabled={busy || !i} onClick={() => move(i, i - 1)}><ArrowUp size={14}/></button>
          <button aria-label={'下移 ' + s.hash.slice(0,8)} disabled={busy || i + 1 === steps.length} onClick={() => move(i, i + 1)}><ArrowDown size={14}/></button>
          {s.action === 'reword' && <textarea aria-label="修改提交说明" value={s.message} maxLength={16000} onChange={e => update(i, {message: e.target.value})}/>}
        </li>)}</ol>
        {steps.length ? <button disabled={busy} className="lg-primary" onClick={async () => {
          if (await write('rebase.execute', {base: plan.base, tipBranch: plan.tipBranch, previewKey: plan.previewKey, steps}, '交互式变基')) setOpen(false)
        }}>执行变基</button> : <p className="lg-note">基准与栈顶之间没有提交。</p>}
      </>}</>}
    {extract && selected && <ExtractPatch {...props}/>}
  </section>
}
export default RebaseBoard
