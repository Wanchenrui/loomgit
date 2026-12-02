import { lazy, Suspense, useRef, useState } from 'react'
import type { Basket, DiffResult, WriteAction } from './types'

const Patch = lazy(() => import('./Patch'))

interface Props {
  split?: boolean;
  result: DiffResult; path: string; kind: 'staged'|'worktree'; baskets: Basket[]; write: WriteAction
  contextLines: number; ignoreWhitespace: boolean; busy: boolean
}

export function PatchSelection({result,split,path,kind,baskets,write,contextLines,ignoreWhitespace,busy}:Props) {
  const [selected, setSelected] = useState<{hunkIndex:number; lineIndices?:number[]}>({hunkIndex:0})
  const [moving,setMoving] = useState(false)
  const anchor = useRef<{h:number;i:number} | null>(null)
  const drag = useRef(false)
  const basketMenu = useRef<HTMLSelectElement>(null)
  const hunks=result.hunks ?? []
  const chunks = split ? (result.text || '').split(/^(?=@@ -)/m) : []
  function select(h:number,i:number,extend:boolean,toggle:boolean) {
    const first=extend && anchor.current?.h===h ? anchor.current.i : i
    let lines=hunks[h].lines.filter(l=>l.kind!=='context' && l.lineIndex>=Math.min(first,i) && l.lineIndex<=Math.max(first,i)).map(l=>l.lineIndex)
    if (toggle && selected.hunkIndex===h && selected.lineIndices) {
      const prev=new Set(selected.lineIndices)
      for(const n of lines) {if(prev.has(n))prev.delete(n);else prev.add(n)}
      lines=Array.from(prev)
    }
    if(!extend) anchor.current={h,i}
    setSelected({hunkIndex:h,lineIndices:lines})
  }
  const noSelection=selected.lineIndices?.length===0
  async function apply(scope:'stage'|'unstage'|'discard') {
    if(noSelection || busy)return
    await write('repository.applyPatch',{path,scope,selection:selected,expectedFileSha:result.fileSha,contextLines,ignoreWhitespace},
      scope==='discard'?'丢弃到回收站':scope==='stage'?'暂存选区':'取消暂存选区')
  }
  function move() {setMoving(true);requestAnimationFrame(()=>basketMenu.current?.focus())}
  return <div className="lg-selection" onPointerUp={()=>{drag.current=false}} onKeyDown={e=>{
    if(e.target instanceof HTMLSelectElement || e.ctrlKey || e.metaKey || e.altKey || e.repeat || busy) return
    const key=e.key.toLowerCase()
    if(key===' ') void apply(kind==='staged'?'unstage':'stage')
    else if(key==='d' && kind==='worktree') void apply('discard')
    else if(key==='m') move()
    else return
    e.preventDefault(); e.stopPropagation()
  }}>
    <div className="lg-selection-tools">
      <span>{selected.lineIndices ? '已选 '+selected.lineIndices.length+' 行' : '差异块 '+(selected.hunkIndex+1)+' / '+hunks.length}</span>
      <button disabled={busy||noSelection} onClick={()=>void apply(kind==='staged'?'unstage':'stage')}><kbd>Space</kbd>{kind==='staged'?'取消暂存':'暂存'}</button>
      {kind==='worktree' && <button disabled={busy||noSelection} onClick={()=>void apply('discard')}><kbd>D</kbd>丢弃</button>}
      <button disabled={busy} onClick={move}><kbd>M</kbd>移动差异块</button>
      {moving && <select ref={basketMenu} aria-label="差异块目标篮子" defaultValue="" onChange={e=>{
        if(e.target.value) void write('changelist.assign',{path,kind,basketId:e.target.value,selection:{hunkIndex:selected.hunkIndex},expectedFileSha:result.fileSha,contextLines,ignoreWhitespace},'移动差异块').then(ok=>{if(ok)setMoving(false)})
      }}><option value="">选择篮子</option>{baskets.map(b=><option key={b.id} value={b.id}>{b.name}</option>)}</select>}
    </div>
    {hunks.map((h,hi)=><div key={h.id+hi} className="lg-patch-block" onFocusCapture={()=>{if(split && selected.hunkIndex!==hi)setSelected({hunkIndex:hi})}}>
      <button className="lg-hunk" aria-pressed={selected.hunkIndex===hi && !selected.lineIndices} onClick={()=>{setSelected({hunkIndex:hi});anchor.current=null}}>{h.header}</button>
      {split && <div className="lg-file-tools">
        {([kind==='staged'?'unstage':'stage',...(kind==='worktree'?['discard']:[])] as const).map(scope=>
          <button key={scope} disabled={busy} onClick={()=>void write('repository.applyPatch',{path,scope,selection:{hunkIndex:hi},expectedFileSha:result.fileSha,contextLines,ignoreWhitespace},scope==='stage'?'暂存差异块':scope==='unstage'?'取消暂存差异块':'丢弃到回收站')}>
            {scope==='stage'?'暂存此块':scope==='unstage'?'取消暂存此块':'丢弃此块'}</button>)}
      </div>}
      {split ? <Suspense fallback={<pre className="lg-raw">{chunks[hi+1]}</pre>}>
        <Patch name={path} text={(chunks[0] || '')+(chunks[hi+1] || '')} split/>
      </Suspense> : h.lines.map(line=>{
        const active=selected.hunkIndex===hi && (!selected.lineIndices || selected.lineIndices.includes(line.lineIndex))
        return <button key={line.lineIndex} type="button" disabled={line.kind==='context'} aria-pressed={line.kind==='context'?undefined:active} className={'lg-code-line '+line.kind}
          onPointerDown={e=>{if(e.button!==0)return;select(hi,line.lineIndex,e.shiftKey,e.ctrlKey||e.metaKey);drag.current=true}}
          onPointerEnter={e=>{if(drag.current && e.buttons===1 && anchor.current?.h===hi)select(hi,line.lineIndex,true,false)}}
          onClick={e=>{if(e.detail===0)select(hi,line.lineIndex,e.shiftKey,e.ctrlKey||e.metaKey)}}>
          <span>{line.oldLine}</span><span>{line.newLine}</span><b>{line.kind==='add'?'+':line.kind==='delete'?'−':' '}</b><code>{line.text}</code>
        </button>
      })}
    </div>)}
  </div>
}
