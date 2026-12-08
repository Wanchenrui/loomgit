import {useEffect, useState} from 'react'
import {errorMessage, type DraftStep, type WorkbenchClient, type WriteAction} from './types'
import './assets.css'

type Recipe = {id: string; title: string; parameters: string[]}
type Head = {name: string; hash: string}
type Event = {id: string; timestamp: number; method: string; paths: string[]}
type Props = {client: WorkbenchClient; repoPath: string; busy: boolean; write: WriteAction}

export function Transfer({client, repoPath, busy, write, preview, onApply}: Props & {
  preview: (steps: DraftStep[]) => void; onApply: () => void
}) {
  const [recipes, setRecipes] = useState<Recipe[]>([])
  const [id, setId] = useState('')
  const [args, setArgs] = useState<Record<string, string>>({})
  const [path, setPath] = useState('')
  const [base, setBase] = useState('')
  const [branch, setBranch] = useState('')
  const [heads, setHeads] = useState<Head[]>([])
  const [source, setSource] = useState('')
  const [message, setMessage] = useState('')
  const [pending, setPending] = useState(false)
  const recipe = recipes.find(r => r.id === id) ?? recipes[0]
  const files = path.split(/\r?\n/).map(s => s.trim()).filter(Boolean)
  const bundle = files.length === 1 && files[0].endsWith('.bundle')
  const patches = files.length > 0 && files.every(f => f.endsWith('.patch'))
  useEffect(() => {
    let live = true
    client.request<{recipes: Recipe[]}>('recipe.list', {repoPath})
      .then(data => { if (live) setRecipes(data.recipes) })
      .catch(e => { if (live) setMessage(errorMessage(e)) })
    return () => {live = false}
  }, [client, repoPath])
  async function run(method: string) {
    setMessage('')
    setPending(true)
    try {
      if (method === 'recipe.preview') {
        const result = await client.request<{steps: DraftStep[]}>(method, {repoPath, id: recipe.id, args})
        preview(result.steps)
      } else if (method === 'shuttle.applyPatchSeries') {
        if (await write(method, {paths: files}, '应用补丁')) onApply()
      } else if (method === 'shuttle.importBundle') {
        const hash = heads.find(h => h.name === source)?.hash
        if (await write(method, {path: files[0], branch, source, hash}, '导入分支')) setHeads([])
      } else if (method === 'shuttle.inspectBundle') {
        const result = await client.request<{heads: Head[]}>(method, {repoPath, path: files[0]})
        setHeads(result.heads)
        setSource(result.heads[0]?.name || '')
        setMessage('基底校验通过')
      } else {
        await client.request(method, {repoPath, path: files[0], base: base.trim()})
        setMessage('已导出 ' + files[0])
      }
    } catch (e) { setMessage(errorMessage(e)) }
    finally { setPending(false) }
  }
  return <section className="lg-assets lg-transfer">
    {recipe && <fieldset disabled={busy || pending}>
      <h3>团队配方</h3>
      <div className="lg-file-tools">
        <select aria-label="团队配方" value={recipe.id} onChange={e => {setId(e.target.value); setArgs({})}}>
          {recipes.map(r => <option key={r.id} value={r.id}>{r.title}</option>)}
        </select>
        {recipe.parameters.map(name => <label key={name}>{name}
          <input value={args[name] || ''} onChange={e => setArgs({...args, [name]: e.target.value})}/></label>)}
        <button onClick={() => void run('recipe.preview')}>预检并预览</button>
      </div>
    </fieldset>}
    <details><summary>离线摆渡</summary><fieldset disabled={busy || pending}>
      <label>本地绝对路径，多个补丁按应用顺序每行一个
        <textarea rows={2} placeholder=".patch / .bundle" value={path} onChange={e => {setPath(e.target.value); setHeads([]); setMessage('')}}/>
      </label>
      <div className="lg-file-tools">
        {files.length <= 1 && <>
          <input placeholder="导出基底，留空导出全部" value={base} onChange={e => setBase(e.target.value)}/>
          <button disabled={!bundle && !patches} onClick={() => void run(bundle ? 'shuttle.exportBundle' : 'shuttle.exportPatch')}>导出</button>
        </>}
        {bundle ? <button onClick={() => void run('shuttle.inspectBundle')}>校验离线包</button>
          : <button disabled={!patches} onClick={() => void run('shuttle.applyPatchSeries')}>应用补丁序列</button>}
      </div>
      {heads.length > 0 && <div className="lg-file-tools">
        <select aria-label="包内引用" value={source} onChange={e => setSource(e.target.value)}>
          {heads.map(h => <option key={h.name} value={h.name}>{h.name} / {h.hash.slice(0, 8)}</option>)}
        </select>
        <input placeholder="新分支名" value={branch} onChange={e => setBranch(e.target.value)}/>
        <button disabled={!branch.trim()} onClick={() => void run('shuttle.importBundle')}>导入新分支</button>
      </div>}
    </fieldset></details>
    {message && <p role="status">{message}</p>}
  </section>
}

export function Timeline({client, repoPath, busy, write}: Props) {
  const [events, setEvents] = useState<Event[]>([])
  const [error, setError] = useState('')
  const [target, setTarget] = useState('')
  useEffect(() => {
    if (busy) return
    let live = true
    client.request<{entries: Event[]}>('oplog.list', {repoPath}).then(data => {
      if (live) {setEvents(data.entries); setTarget(''); setError('')}
    }).catch(e => { if (live) setError(errorMessage(e)) })
    return () => {live = false}
  }, [client, repoPath, busy])
  return <section className="lg-assets lg-transfer">
    <h3>本地操作时间线</h3>
    {error && <p role="alert">{error}</p>}
    {!events.length && !error && <p className="lg-note">暂无可撤销的本地操作</p>}
    <div className="lg-oplog">{events.map((event, index) => <div className="lg-asset-row" key={event.id}>
      <time>{new Date(event.timestamp).toLocaleString()}</time>
      <code>{event.method}</code><span>{event.paths.slice(0, 2).join('，')}</span>
      <button disabled={busy} onClick={() => index && target !== event.id ? setTarget(event.id)
        : void write('oplog.undo', {id: event.id}, '撤销本地操作')}>
        {!index ? '撤销上一步' : target === event.id ? '确认撤销最近 ' + (index + 1) + ' 步' : '回到操作前'}
      </button>
    </div>)}</div>
  </section>
}
