import { lazy, Suspense, useCallback, useEffect, useId, useMemo, useRef, useState } from 'react'
import { AlertCircle, Archive, ChevronDown, ChevronRight, CircleCheck, Command, FileDiff, FolderGit2, FolderOpen, GitBranch, GitCommitHorizontal, History, GitPullRequest, RefreshCw, Terminal, Upload, Waypoints, X } from 'lucide-react'
import { Baskets } from './Baskets'
import type { BranchRequest } from './ForgeStudio'
import { Timeline, Transfer } from './Transfer'
import type { DraftStep, SourceLocation, Ledger, TrashEntry } from './types'
import { canRestore, sectionRows, sections } from './items'
import type { PlanInput, PlanMode } from './PlanDrawer'
import { checkoutFor, errorMessage, type Commit, type Recovery, type ReflogEntry, type Section, type Snapshot, type WorkbenchProps } from './types'
import { useRepository } from './useRepository'
import './workbench.css'

const Canvas = lazy(() => import('./Canvas').then((m) => ({default: m.Canvas})))
const PlanDrawer = lazy(() => import('./PlanDrawer').then((m) => ({default: m.PlanDrawer})))
const ForgeStudio = lazy(() => import('./ForgeStudio').then(m => ({default: m.ForgeStudio})))
const PluginDrawer = lazy(() => import('./PluginDrawer').then(m => ({default: m.PluginDrawer})))
const icons = {changes: FileDiff, branches: GitBranch, history: GitCommitHorizontal, shelves: Archive, recovery: History, collaboration: GitPullRequest}
type Drawer = { mode: PlanMode; draft?: DraftStep[]; reviewed: Snapshot } | {mode: 'restore'; reviewed: Snapshot; record: Recovery}

export function Workbench({client, chooseDirectory, initialPath}: WorkbenchProps) {
  const {repo, records, error, notice, busy, load, write, setError} = useRepository(client, initialPath)
  const [section, setSection] = useState<Section>('changes')
  const [selected, setSelected] = useState<Partial<Record<Section, string>>>({})
  const [branchRequest, setBranchRequest] = useState<BranchRequest>()
  const [openRequest, setOpenRequest] = useState<BranchRequest>()
  const [location, setLocation] = useState<SourceLocation>()
  const [graphCommit,setGraphCommit] = useState<{path:string;commit:Commit}>()
  const [drawer, setDrawer] = useState<Drawer | null>(null)
  const [connecting, setConnecting] = useState(false)
  const [input, setInput] = useState('')
  const [ledger,setLedger]=useState<Ledger>()
  const [trash,setTrash]=useState<TrashEntry[]>([])
  const [recent,setRecent]=useState<string[]>([])
  const [progress,setProgress]=useState<string[]>([])
  const [prompts,setPrompts]=useState<{requestId:unknown;prompt:string}[]>([])
  const [secret,setSecret]=useState('')
  const prompt=prompts[0]
  async function answer(value:string|null) {
    if(!prompt)return
    setSecret('');setPrompts(items=>items.slice(1))
    try {await client.request('auth.reply',{requestId:prompt.requestId,value})} catch(e){setError(errorMessage(e))}
  }
  useEffect(()=>client.subscribe?.((method,p)=>{
    if (method === 'host.history' && typeof p.path === 'string') {
      setLocation({path: p.path, startLine: Number(p.startLine) || undefined, endLine: Number(p.endLine) || undefined,
        commit: typeof p.commit === 'string' ? p.commit : undefined})
      setSection('history')
      setSelected(previous => ({...previous, history: String(p.commit || '')}))
    }
    if(method==='plan.progress' && p.repoPath===repo?.path)setProgress(lines=>[...lines.slice(-199),String(p.line)])
    if(method==='auth.prompt')setPrompts(items=>[...items,{requestId:p.requestId,prompt:String(p.prompt)}])
  }),[client,repo?.path])
  useEffect(()=>{
    let live=true
    if(!repo || connecting)void client.request<string[]>('recent.list',{}).then(r=>{if(live)setRecent(r)}).catch(()=>{})
    return ()=>{live=false}
  },[client,repo?.path,connecting])
  useEffect(()=>{
    if(!repo)return
    let live=true
    void client.request<Ledger>('changelist.list',{repoPath:repo.path}).then(v=>{if(live)setLedger(v)}).catch(e=>{if(live)setError(errorMessage(e))})
    if(section==='recovery')void client.request<TrashEntry[]>('trash.list',{repoPath:repo.path}).then(v=>{if(live)setTrash(v)}).catch(e=>{if(live)setError(errorMessage(e))})
    return ()=>{live=false}
  },[repo,client,section,setError])
  useEffect(() => { setDrawer(null);setLedger(undefined);setTrash([]) }, [repo?.path])
  const root = useRef<HTMLDivElement>(null)
  const canvas = useRef<HTMLElement>(null)
  const sectionRef = useRef<HTMLElement>(null)
  const restoreFocus = useRef<HTMLElement | null>(null)
  const formId = useId()
  const [log, setLog] = useState<{repo: Snapshot; entries: ReflogEntry[]} | null>(null)
  useEffect(() => {
    if (section !== 'recovery' || !repo) return
    let active = true
    client.request<ReflogEntry[]>('repository.reflog', {repoPath: repo.path}).then((entries) => {
      if (active) setLog({repo, entries})
    }).catch((e) => { if (active) setError(errorMessage(e)) })
    return () => { active = false }
  }, [client, section, repo, setError])
  const lists = useMemo(() => repo && sectionRows(repo, records, log?.repo === repo ? log.entries : [], ledger,trash), [repo, records, log,ledger,trash])
  const rows = lists?.[section] ?? []
  const picked = graphCommit?.path===repo?.path ? graphCommit?.commit : undefined
  const deepRow = section==='history' && picked && selected.history===picked.hash
    ? {key:picked.hash,label:picked.message,group:'提交历史',target:{kind:'commit' as const,commit:picked}} : undefined
  const row = deepRow ?? rows.find((item) => item.key === selected[section]) ?? rows[0]
  const activeIndex = rows.findIndex((item) => item === row)
  const closeDrawer = useCallback(() => { setDrawer(null); restoreFocus.current?.focus() }, [])
  const openDrawer = (next: Drawer) => {
    restoreFocus.current = document.activeElement instanceof HTMLElement ? document.activeElement : root.current
    setProgress([])
    setDrawer(next)
    setConnecting(false)
  }
  useEffect(() => {
    if (!drawer) return
    const id = requestAnimationFrame(() => root.current?.querySelector<HTMLElement>('.lg-drawer input:not([type="checkbox"]), .lg-drawer header button')?.focus())
    return () => cancelAnimationFrame(id)
  }, [drawer])
  const openPlan = (mode: PlanMode) => {
    if (repo && !busy) openDrawer({mode, reviewed: repo})
  }
  const openRestore = (record?: Recovery) => {
    if (!repo || busy) return
    const target = record || records.find(canRestore)
    if (target) openDrawer({mode: 'restore', reviewed: repo, record: target})
    else { setSection('recovery'); setDrawer(null) }
  }
  function preview(draft: DraftStep[]) {
    if (repo && !busy) openDrawer({mode: 'compose', reviewed: repo, draft})
  }
  function undo() {
    if (repo && !busy) void write('oplog.undo', {}, '撤销上一步')
  }
  function stage() {
    const target = row?.target
    if (!target || (target.kind !== 'worktree' && target.kind !== 'staged')) return
    void write('repository.changeIndex', {file: target.file.path, action: target.kind === 'staged' ? 'unstage' : 'stage'},
      target.kind === 'staged' ? '取消暂存' : '暂存')
  }
  async function openPath(path: string) {
    if (!path.trim() || busy) return
    setDrawer(null)
    setConnecting(false)
    setSelected({})
    setSection('changes')
    await load(path.trim())
  }
  async function browse() {
    if (busy) return
    if (!chooseDirectory) { setConnecting(true); return }
    try {
      const path = await chooseDirectory()
      if (path) await openPath(path)
    } catch (e) { setError(errorMessage(e)) }
  }
  const keyboard = useRef<(event: KeyboardEvent) => void>(() => {})
  useEffect(() => {
    keyboard.current = (event) => {
      const target = event.target
      if (event.defaultPrevented || event.isComposing || event.altKey || (event.shiftKey && event.key !== '?') || !(target instanceof Element)) return
      if (!root.current?.contains(target) && target !== document.body && target !== document.documentElement) return
      if (event.key === 'Escape') {
        if (drawer) { event.preventDefault(); closeDrawer() }
        else if (connecting) { event.preventDefault(); setConnecting(false) }
        return
      }
      if (target.closest('input,textarea,select,[contenteditable="true"]') || !repo || drawer || connecting) return
      const key = event.key.toLowerCase()
      let handled = true
      if ((event.ctrlKey || event.metaKey) && key === 'k') openPlan('compose')
      else if ((event.ctrlKey || event.metaKey) && key === 'z') { if (!event.repeat) undo() }
      else if (event.ctrlKey || event.metaKey) return
      else if (/^[1-6]$/.test(key)) {
        const id = sections[Number(key) - 1].id
        setSection(id)
        sectionRef.current?.querySelector<HTMLElement>('[data-section="' + id + '"]')?.focus()
      } else if ((key === 'arrowdown' || key === 'arrowup') && sectionRef.current?.contains(target) && rows.length) {
        const index = Math.min(rows.length - 1, Math.max(0, activeIndex + (key === 'arrowdown' ? 1 : -1)))
        setSelected({...selected, [section]: rows[index].key})
        sectionRef.current.querySelector<HTMLElement>('[data-row="' + index + '"]')?.focus()
      } else if (key === ' ' && row?.target && 'file' in row.target && (!target.closest('button') || target.closest('[data-row],[data-section]'))) {
        if (!event.repeat) stage()
      } else if (key === 'enter' && target.closest('[data-row]')) (canvas.current?.querySelector<HTMLElement>('.lg-hunk') || canvas.current)?.focus()
      else if (key === 'c') openPlan('commit')
      else if (key === 'p') openPlan('publish')
      else if (key === 'z') { if (!event.repeat) undo() }
      else if (key === '?') openPlan('compose')
      else handled = false
      if (handled) event.preventDefault()
    }
  })
  useEffect(() => {
    const dispatch = (event: KeyboardEvent) => keyboard.current(event)
    window.addEventListener('keydown', dispatch)
    return () => window.removeEventListener('keydown', dispatch)
  }, [])
  const selectedFile = row?.target && 'file' in row.target
  const indicator = busy || notice
  return <div className="loomgit" ref={root} tabIndex={-1}>
    <header className="lg-top"><div className="lg-brand"><Waypoints/><strong>LoomGit</strong><span>织仓</span></div>
      {repo && <div className="lg-repo-label" title={repo.path}><FolderGit2/><span>{repo.name}</span><span className="lg-top-divider">/</span><GitBranch/><code>{repo.currentBranch}</code></div>}
      <div className="lg-top-actions">{repo && <button disabled={Boolean(busy)} title="刷新仓库" aria-label="刷新仓库" onClick={() => { setDrawer(null); void load(repo.path, true) }}><RefreshCw/></button>}
        {repo && <button aria-label="打开仓库" onClick={() => setConnecting(true)} disabled={Boolean(busy)}><FolderOpen/><span>打开仓库</span></button>}
        {repo && <button aria-label="操作组合" onClick={() => openPlan('compose')} disabled={Boolean(busy)}><Command/><span>操作组合</span><kbd>Ctrl K</kbd></button>}</div>
    </header>
    {prompt && <form className="lg-alert" onSubmit={e=>{e.preventDefault();void answer(secret)}}><label>{prompt.prompt}<input aria-label="Git 凭据" type="password" autoFocus autoComplete="off" value={secret} onChange={e=>setSecret(e.target.value)}/></label><button>确认</button><button type="button" onClick={()=>void answer(null)}>取消</button></form>}
    {error && <div className="lg-alert" role="alert"><AlertCircle/><div><strong>操作未完成</strong><span>{error}</span></div>
      <button aria-label="关闭诊断" onClick={() => setError('')}><X/></button></div>}
    {!repo || connecting ? <main className="lg-connect">
      <FolderGit2 size={42}/><h1>{repo ? '切换本地仓库' : '打开本地仓库'}</h1><p>选择 Git 工作目录，查看变更、提交与恢复记录。</p>
      <form onSubmit={(e) => { e.preventDefault(); void openPath(input) }}><label htmlFor={formId}>仓库路径</label>
        <div><input id={formId} autoComplete="off" value={input} placeholder="输入工作目录的完整路径" onChange={(e) => setInput(e.target.value)}/>
          <button className="lg-primary" disabled={Boolean(busy) || !input.trim()}>打开</button></div></form>
      {chooseDirectory && <button disabled={Boolean(busy)} onClick={() => void browse()}><FolderOpen/>选择文件夹</button>}
      {recent.length>0 && <section className="lg-recent"><h2>最近打开</h2>{recent.map(path=><div key={path}><button disabled={Boolean(busy)} onClick={()=>void openPath(path)}>{path}</button><button aria-label={'移除 '+path} onClick={()=>void client.request<string[]>('recent.remove',{repoPath:path}).then(setRecent).catch(e=>setError(errorMessage(e)))}><X/></button></div>)}</section>}
      {repo && <button onClick={() => setConnecting(false)}>返回工作台</button>}
    </main> : <div className={'lg-body' + (drawer ? ' has-drawer' : '')}>
      <nav className="lg-stack" aria-label="仓库状态栈" ref={sectionRef}>
        <h1>工作台</h1>
        {sections.map((group, i) => {
          const Icon = icons[group.id]
          const open = section === group.id
          const entries = lists![group.id]
          return <section className={'lg-group' + (open ? ' is-open' : '')} key={group.id}>
            <button className="lg-group-button" data-section={group.id} onClick={() => setSection(group.id)} aria-expanded={open}>
              <kbd>{i + 1}</kbd><Icon/><strong>{group.title}</strong><span className="lg-count">{group.id === 'changes' ? repo.files.length : entries.length}</span>
              {open ? <ChevronDown/> : <ChevronRight/>}</button>
            {open && <div className="lg-entries">{group.id==='changes' && <Baskets baskets={ledger?.baskets??[]} write={write} busy={Boolean(busy)}/>}
              {!entries.length && <p className="lg-note">{group.empty}</p>}
              {entries.map((item, index) => <div key={item.key}>
                {entries[index - 1]?.group !== item.group && <h3>{item.group}</h3>}
                <button className="lg-row" data-row={index} aria-current={row?.key === item.key ? 'true' : undefined}
                  title={[item.label, item.detail].filter(Boolean).join(' · ')}
                  onClick={() => setSelected({...selected, [section]: item.key})} onFocus={() => setSelected({...selected, [section]: item.key})}>
                  {item.mark && <code className={'lg-mark status-' + item.mark}>{item.mark}</code>}
                  <span><strong>{item.label}</strong>{item.detail && <small>{item.detail}</small>}</span></button>
                {item.target.kind === 'branch' && item.target.branch.current && branchRequest && branchRequest.repoPath === repo.path && branchRequest.head === repo.currentBranch &&
                  <button className="lg-branch-review" aria-label={'打开评审 ' + branchRequest.id} onClick={() => {
                    setOpenRequest(branchRequest); setSection('collaboration'); setSelected({...selected, collaboration: 'forge'})
                  }}><GitPullRequest/>{branchRequest.provider === 'gitlab' ? '!' : '#'}{branchRequest.id}{branchRequest.ci && <small>CI {branchRequest.ci}</small>}</button>}
              </div>)}</div>}
          </section>
        })}
      </nav>
      <main className="lg-canvas" ref={canvas} tabIndex={-1} aria-label="焦点预览">
        {repo.operationInProgress && <p className="lg-warning">仓库正在执行 {repo.operationInProgress}</p>}
        <Suspense fallback={<p className="lg-note">正在打开预览…</p>}>
          {section === 'shelves' && <Transfer key={repo.path} client={client} repoPath={repo.path} busy={Boolean(busy)} write={write}
            preview={preview} onApply={() => setSection('changes')}/>}
          {section === 'recovery' && <Timeline key={repo.path} client={client} repoPath={repo.path} busy={Boolean(busy)} write={write}/>}
          {section === 'collaboration' ? row?.target.kind === 'plugins' ? <PluginDrawer preview={preview} baskets={ledger?.baskets ?? []} key={repo.path} client={client} repoPath={repo.path}/> :
            <ForgeStudio key={repo.path} client={client} repo={repo} write={write} busy={Boolean(busy)} onBranchRequest={setBranchRequest} openRequest={openRequest?.repoPath === repo.path ? openRequest : undefined}/> : <Canvas location={section === 'history' ? location : undefined} key={repo.path + ':' + (section==='history' || section==='branches' ? 'graph' : section==='changes' && (repo.hasConflicts || repo.operationInProgress) ? 'merge' : row?.key ?? section)} repo={repo} row={row} section={section} client={client} busy={Boolean(busy)} onStage={stage} write={write} baskets={ledger?.baskets??[]}
          onCommit={(commit) => {setGraphCommit({path:repo.path,commit});setSection('history'); setSelected({...selected, history: commit.hash})}}
          onRestore={() => {if (row?.target.kind === 'record') openRestore(row.target.record)}}/>}</Suspense>
      </main>
      {drawer?.mode === 'restore' ? <aside className="lg-drawer" aria-label="恢复快照"><header><h2>恢复快照</h2>
        <button aria-label="关闭抽屉" onClick={closeDrawer}><X/></button></header><div className="lg-drawer-body">
        <h3>{drawer.record.title}</h3><p>将当前仓库恢复到这次操作前的提交和已保存的工作区。</p>
        <dl className="lg-details"><dt>起始提交</dt><dd><code>{drawer.record.preHead}</code></dd><dt>原分支</dt><dd>{drawer.record.branch}</dd></dl>
        </div><footer><button className="lg-primary" disabled={Boolean(busy)} onClick={async () => {
          if (await write('recovery.rollback', {recordId: drawer.record.id, expected: checkoutFor(drawer.reviewed)}, '正在恢复')) closeDrawer()
        }}>确认恢复</button></footer></aside>
      : drawer && <Suspense fallback={<aside className="lg-drawer lg-note">正在打开操作组合…</aside>}>
        <PlanDrawer draft={drawer.draft} key={drawer.mode} mode={drawer.mode} client={client} repo={drawer.reviewed} baskets={ledger?.baskets??[]} progress={progress} busy={Boolean(busy)} onClose={closeDrawer}
          onRun={async (plan: PlanInput) => {
            if (await write('plan.execute', {...plan}, '正在执行操作组合')) {
              closeDrawer()
              if (plan.steps.some((step) => step.operation === 'reflog')) {
                setSection('recovery')
                setSelected({...selected, recovery: 'reflog:0'})
              }
            }
          }}/></Suspense>}
    </div>}
    <footer className="lg-footer">{repo && <div className="lg-keys">
      <button disabled={!selectedFile || Boolean(busy) || Boolean(drawer)} onClick={stage}><kbd>Space</kbd>{row?.target.kind === 'staged' ? '取消暂存' : '暂存'}</button>
      <button disabled={Boolean(busy)} onClick={() => openPlan('commit')}><kbd>C</kbd>提交</button>
      <button disabled={Boolean(busy)} onClick={() => openPlan('publish')}><kbd>P</kbd>同步发布</button>
      <button disabled={Boolean(busy)} onClick={undo}><kbd>Z</kbd>撤销</button></div>}
      <div className="lg-status" role="status" title={indicator || undefined}>{busy ? <Terminal/> : <CircleCheck/>}<span>{indicator || (repo ? '已连接本地仓库' : '等待打开仓库')}</span></div>
      {repo?.tracking && <small title={repo.tracking}><Upload/>{repo.ahead} ↑ · {repo.behind} ↓</small>}
    </footer>
  </div>
}
