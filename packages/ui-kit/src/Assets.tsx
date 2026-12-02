import { useEffect, useState } from 'react'
import type { FormEvent } from 'react'
import { DiffPane } from './DiffPane'
import { errorMessage, type Snapshot, type WorkbenchClient, type WriteAction } from './types'
import type { Row } from './items'
import './assets.css'

type Props = {repo:Snapshot; client:WorkbenchClient; write:WriteAction; busy:boolean}
function fields(e:FormEvent<HTMLFormElement>) {
  e.preventDefault()
  return Object.fromEntries(new FormData(e.currentTarget).entries()) as Record<string,string>
}
function useAsset<T>(repo:Snapshot, client:WorkbenchClient, method?:string) {
  const [value,setValue] = useState<T>()
  const [error,setError] = useState('')
  useEffect(()=>{
    let live=true
    setError(''); setValue(undefined)
    if(method) void client.request<T>(method,{repoPath:repo.path}).then(data=>{if(live)setValue(data)})
      .catch(err=>{if(live)setError(errorMessage(err))})
    return ()=>{live=false}
  },[client,repo,method])
  return {value,error}
}
type Module = {path:string;url:string;head:string|null;index:string;dirty:boolean;drift:boolean}
type Tag = {name:string;hash:string;type:string;message:string}
type Locks = {available:boolean;locks?:{path:string;owner?:{name:string}}[]}

export function Assets({repo,client,write,busy,row}:Props & {row?:Row}) {
  const t=row?.target
  const group=t?.kind==='asset'?t.asset:t?.kind
  const tags=useAsset<Tag[]>(repo,client,group==='tag'?'tag.list':undefined)
  const modules=useAsset<Module[]>(repo,client,group==='submodule'?'submodule.list':undefined)
  const lfs=useAsset<{available:boolean;files?:string[]}>(repo,client,group==='lfs'?'lfs.status':undefined)
  const [tagKind,setTagKind]=useState('lightweight')
  const [locks,setLocks]=useState<Locks>()
  const [error,setError]=useState('')
  const [opening,setOpening]=useState(false)
  const [openAfter,setOpenAfter]=useState(true)
  const open=async(path:string)=>{
    setError('');setOpening(true)
    try {await client.request('host.openWorktree',{repoPath:repo.path,path})}
    catch(err){setError(errorMessage(err))}
    finally {setOpening(false)}
  }
  const loadLocks=async()=>{
    try {setLocks(await client.request<Locks>('lfs.locks',{repoPath:repo.path}));setError('')}
    catch(err){setError(errorMessage(err))}
  }
  const failure=error || tags.error || modules.error || lfs.error
  return <section className="lg-assets">
    <h2>{row?.label || '工作树'}</h2>
    {failure && <p role="alert" className="lg-warning">{failure}</p>}
    <fieldset disabled={busy || opening}>
    {t?.kind==='tree' && <>
      <dl className="lg-details"><dt>目录</dt><dd>{t.tree.path}</dd><dt>HEAD</dt><dd><code>{t.tree.head}</code></dd></dl>
      <div className="lg-file-tools"><button onClick={()=>void open(t.tree.path)}>在新窗口打开</button>
      {repo.worktrees[0]?.path!==t.tree.path && <>
        <button onClick={()=>void write(t.tree.locked?'worktree.unlock':'worktree.lock',{path:t.tree.path},t.tree.locked?'解锁工作树':'锁定工作树')}>{t.tree.locked?'解锁':'锁定'}</button>
        {!t.tree.locked && <details><summary>移除工作树</summary><button onClick={()=>void write('worktree.remove',{path:t.tree.path},'移除工作树')}>确认移除 {t.tree.path}</button></details>}</>}
      </div>
      <h3>新建工作树</h3>
      <form onSubmit={e=>void write('worktree.add',{...fields(e),openInHost:openAfter},'创建工作树')}>
        <label>新目录<input name="path" required placeholder="分身目录的绝对路径"/></label>
        <label>起点<input name="revision" defaultValue="HEAD" list="lg-revisions"/></label>
        <datalist id="lg-revisions">{repo.branches.map(b=><option key={b.name} value={b.name}/>)}</datalist>
        <label>新分支（可选）<input name="branch"/></label>
        <label><input type="checkbox" checked={openAfter} onChange={e=>setOpenAfter(e.target.checked)}/>创建后在新窗口打开</label>
        <button className="lg-primary">创建工作树</button></form>
      <button onClick={()=>void write('worktree.prune',{},'清理已失效的工作树记录')}>清理失效记录</button>
    </>}
    {t?.kind==='stash' && <>
      <code>{t.stash.selector} · {t.stash.hash}</code>
      <div className="lg-file-tools">{([['apply','应用'],['pop','弹出'],['drop','移入回收站']] as const).map(([op,label])=><button key={op} onClick={()=>void write('stash.'+op,t.stash as unknown as Record<string,unknown>,label+'搁置')}>{label}</button>)}</div>
      <form onSubmit={e=>{const {path}=fields(e);void write('stash.checkoutPaths',{...t.stash,paths:[path]},'检出文件')}}><label>搁置内的文件<input required name="path" placeholder="仓库相对路径"/></label><button>检出文件</button></form>
      <form onSubmit={e=>{const data=fields(e);void write('stash.branch',{...t.stash,...data},'搁置转分支')}}><label>新分支<input required name="branch"/></label><button>转为分支</button></form>
    </>}
    {group==='tag' && <>
      <form onSubmit={e=>void write('tag.create',{...fields(e),kind:tagKind},'创建标签')}>
        <label>标签名<input name="name" required/></label><label>目标<input name="revision" defaultValue="HEAD" required/></label>
        <label>类型<select value={tagKind} onChange={e=>setTagKind(e.target.value)}><option value="lightweight">轻量</option><option value="annotated">附注</option><option value="signed">签名</option></select></label>
        {tagKind!=='lightweight' && <label>标签说明<textarea name="message" required/></label>}<button>创建标签</button></form>
      {tags.value?.length===0 && <p>仓库中还没有标签。</p>}
      {tags.value?.map(tag=><div className="lg-asset-row" key={tag.name}><strong>{tag.name}</strong><code>{tag.hash.slice(0,10)}</code><span>{tag.message}</span>
        <details><summary>删除</summary><button onClick={()=>void write('tag.delete',{name:tag.name,hash:tag.hash},'删除标签')}>确认删除 {tag.name}</button></details></div>)}
    </>}
    {group==='submodule' && <>
      {modules.value?.length===0 && <p>当前仓库没有子模块。</p>}
      {modules.value?.map(m=><section className="lg-module" key={m.path}><h3>{m.path}</h3><p>{m.url}</p>
        <dl className="lg-details"><dt>父仓索引</dt><dd><code>{m.index}</code></dd><dt>当前检出</dt><dd><code>{m.head || '未初始化'}</code></dd></dl>
        {m.drift && <p className="lg-warning">子模块指针已偏移。请核对上方两个提交。</p>}
        {m.dirty && <p>子模块内有未提交改动。</p>}
        <div className="lg-file-tools">{!m.head && <button onClick={()=>void write('submodule.init',{path:m.path},'初始化子模块')}>初始化</button>}
          <button onClick={()=>void write('submodule.update',{path:m.path},'检出父仓记录的版本')}>检出父仓版本</button>
          <button onClick={()=>void write('submodule.sync',{path:m.path},'同步子模块地址')}>同步地址</button></div>
        {m.head && (m.dirty||m.drift) && <form onSubmit={e=>void write('submodule.commitLink',{path:m.path,head:m.head,index:m.index,...fields(e)},'更新父仓指针')}>
          {m.dirty && <label>子模块提交说明<textarea name="message" required/></label>}
          <button>{m.dirty?'提交子模块并暂存父仓指针':'暂存已核对的子模块指针'}</button></form>}
      </section>)}
    </>}
    {group==='lfs' && <>
      {lfs.value && !lfs.value.available && <p>当前 Git 未安装 Git LFS。</p>}
      {lfs.value?.available && <><div className="lg-file-tools"><button onClick={()=>void write('lfs.pull',{},'拉取 LFS 文件')}>拉取文件</button><button onClick={()=>void loadLocks()}>查看远端锁</button></div>
        <h3>跟踪文件</h3>{lfs.value.files?.length===0 && <p>当前没有 LFS 文件。</p>}
        {lfs.value.files?.map(path=><div className="lg-asset-row" key={path}><code>{path}</code><button onClick={async()=>{if(await write('lfs.lock',{path},'锁定文件'))await loadLocks()}}>锁定</button></div>)}
        {locks && <><h3>远端锁</h3>{!locks.locks?.length && <p>没有远端锁。</p>}{locks.locks?.map(l=><div className="lg-asset-row" key={l.path}><code>{l.path}</code><span>{l.owner?.name}</span><button onClick={async()=>{if(await write('lfs.unlock',{path:l.path},'解锁文件'))await loadLocks()}}>解锁</button></div>)}</>}</>}
    </>}
    </fieldset>
    {t?.kind==='stash' && <DiffPane client={client} repo={repo} request={{kind:'stash',hash:t.stash.hash}} name={t.stash.selector}/>}
  </section>
}

export function Bisect({repo,client,write,busy}:Props) {
  const [open,setOpen]=useState(false)
  const [error,setError]=useState('')
  const {value,error:readError}=useAsset<{active:boolean;finished?:boolean;log?:string}>(repo,client,open||repo.bisectActive?'bisect.status':undefined)
  return <details className="lg-assets lg-bisect" open={open || repo.bisectActive} onToggle={e=>setOpen(e.currentTarget.open)}>
    <summary>{repo.bisectActive?'二分排障进行中':'二分排障'}</summary>
    {(error||readError) && <p role="alert">{error||readError}</p>}
    <fieldset disabled={busy}>{value?.active ? <>
      <pre className="lg-raw">{value.log}</pre>
      {!value.finished && <><div className="lg-file-tools">{([['good','正常'],['bad','异常'],['skip','跳过']] as const).map(([mark,label])=><button key={mark} onClick={()=>void write('bisect.mark',{mark},'标记'+label)}>{label}</button>)}</div>
      <form onSubmit={e=>{const data=fields(e);try {const args:unknown=JSON.parse(data.args||'[]');if(!Array.isArray(args)||args.some(v=>typeof v!=='string'))throw Error('测试参数须为 JSON 字符串数组。');setError('');void write('bisect.run',{command:data.command,args},'运行二分测试')}catch(err){setError(errorMessage(err))}}}>
        <label>测试程序<input name="command" required placeholder="例如 cargo"/></label><label>参数（JSON 数组）<input name="args" placeholder='["test"]'/></label><button>自动运行</button></form></>}
      <button onClick={()=>void write('bisect.reset',{},'结束二分并返回原分支')}>结束并返回原分支</button>
    </>:value && <form onSubmit={e=>void write('bisect.start',fields(e),'开始二分排障')}>
      <label>正常提交<input name="good" required/></label><label>异常提交<input name="bad" defaultValue="HEAD" required/></label><button>开始二分</button></form>}</fieldset>
  </details>
}
