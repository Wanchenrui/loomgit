import { lazy, Suspense, useEffect, useState } from 'react'
import { PatchSelection } from './PatchSelection'
import type { Basket, WriteAction } from './types'
import { Columns2, Rows3 } from 'lucide-react'
import { errorMessage, type DiffRequest, type DiffResult, type Snapshot, type WorkbenchClient } from './types'

const Patch = lazy(() => import('./Patch'))

export function DiffPane({client, repo, request, name, write, baskets=[], busy=false}: {client: WorkbenchClient; repo: Snapshot; request: DiffRequest; name: string; write?:WriteAction; baskets?:Basket[]; busy?:boolean}) {
  const [result, setResult] = useState<DiffResult | null>(null)
  const [semantic, setSemantic] = useState(true)
  const [split, setSplit] = useState(false)
  const [expanded, setExpanded] = useState(false)
  const [retry, setRetry] = useState(0)
  const [ignoreWhitespace,setIgnoreWhitespace] = useState(false)
  const contextLines=expanded?30:3
  const interactive=Boolean(write && (request.kind==='staged'||request.kind==='worktree'))
  const body = JSON.stringify(request)
  useEffect(() => {
    let current = true
    setResult(null)
    client.request<DiffResult>('repository.diff', {repoPath: repo.path, request: {...JSON.parse(body), expanded, interactive, contextLines, ignoreWhitespace}})
      .then((value) => { if (current) setResult(value) })
      .catch((error) => { if (current) setResult({ok: false, message: errorMessage(error)}) })
    return () => { current = false }
  }, [client, repo, body, expanded, retry, interactive, contextLines, ignoreWhitespace])
  const structured = semantic && result?.structured
  const text = result?.text ?? ''
  return <section className="lg-diff" aria-label="差异预览">
    <div className="lg-diff-tools"><strong>差异预览</strong>{result?.encoding && <small>{result.encoding} · {result.eol}</small>}
      {result?.structured && <div className="lg-toggle" role="group" aria-label="差异视图">
        <button aria-pressed={semantic} onClick={() => setSemantic(true)}>语义视图</button>
        <button aria-pressed={!semantic} onClick={() => setSemantic(false)}>原始文本</button>
      </div>}
      {!structured && <>{interactive && <><button aria-pressed={ignoreWhitespace} onClick={()=>setIgnoreWhitespace(!ignoreWhitespace)}>忽略空白</button><button aria-pressed={expanded} onClick={()=>setExpanded(!expanded)}>{expanded?'收起上下文':'展开上下文'}</button></>}<div className="lg-toggle" aria-label="差异布局">
      <button type="button" aria-pressed={!split} onClick={() => setSplit(false)}><Rows3/>统一</button>
      <button type="button" aria-pressed={split} onClick={() => setSplit(true)}><Columns2/>并排</button>
    </div></>}</div>
    {result?.structuredError && <p className="lg-warning" role="status">语义对比失败，已显示原始差异。{result.structuredError}</p>}
    {!result ? <p className="lg-note" role="status">正在读取差异…</p>
      : result.ok === false ? <div className="lg-note" role="alert">{result.message} <button onClick={() => setRetry(retry + 1)}>重试</button></div>
      : structured ? <div className="lg-semantic">{structured.groups.filter(group => group.changes.length).map(group =>
        <section key={group.name}><h3>{group.name}</h3><table aria-label={group.name}><thead><tr><th>参数</th><th>变更</th><th>原值</th><th>新值</th></tr></thead>
          <tbody>{group.changes.map(change => <tr key={change.key}><th scope="row"><code>{change.key}</code></th>
            <td>{{added:'新增',modified:'修改',removed:'删除'}[change.kind]}</td><td><code>{change.old ?? '—'}</code></td><td><code>{change.new ?? '—'}</code></td></tr>)}</tbody>
        </table></section>)}
        {!structured.groups.some(group => group.changes.length) && <p className="lg-note">参数和节点值一致。</p>}
      </div>
      : interactive && write && result.hunks?.length && (request.kind==='staged'||request.kind==='worktree') ? <PatchSelection key={result.fileSha+':'+contextLines+':'+ignoreWhitespace} result={result} split={split} path={request.path} kind={request.kind} write={write} baskets={baskets} busy={busy} contextLines={contextLines} ignoreWhitespace={ignoreWhitespace}/>
      : text ? <Suspense fallback={<pre className="lg-raw">{text}</pre>}><Patch name={name} text={text} split={split}/></Suspense>
      : <p className="lg-note">没有可显示的文本差异。</p>}
    {!structured && result?.truncated && <p className="lg-note">当前显示部分差异。{!expanded && <button onClick={() => setExpanded(true)}>读取更多</button>}</p>}
  </section>
}
