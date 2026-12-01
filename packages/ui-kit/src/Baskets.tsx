import { useState } from 'react'
import type { Basket, WriteAction } from './types'
export function Baskets({baskets,write,busy}:{baskets:Basket[];write:WriteAction;busy:boolean}) {
  const [id,setId]=useState('')
  const [name,setName]=useState('')
  const [locked,setLocked]=useState(false)
  function choose(id:string) {
    setId(id)
    const b=baskets.find(b=>b.id===id)
    setName(b?.name??'');setLocked(b?.locked??false)
  }
  return <details className="lg-baskets"><summary>管理变更篮子</summary><fieldset disabled={busy}>
    <select aria-label="选择管理的篮子" value={id} onChange={e=>choose(e.target.value)}><option value="">新建篮子</option>{baskets.map(b=><option key={b.id} value={b.id}>{b.name}{b.locked?'（锁定）':''}</option>)}</select>
    <label>名称<input value={name} maxLength={100} onChange={e=>setName(e.target.value)}/></label>
    <label><input type="checkbox" checked={locked} onChange={e=>setLocked(e.target.checked)}/>锁定并从提交中排除</label>
    <div><button disabled={!name.trim()} onClick={()=>void write('changelist.save',{id,name,locked},'保存篮子').then(ok=>{if(ok)choose('')})}>保存</button>
    {id && !['default','local-debug'].includes(id) && <button onClick={()=>void write('changelist.save',{id,delete:true},'删除篮子').then(ok=>{if(ok)choose('')})}>删除</button>}</div>
    {id && <div><button onClick={()=>void write('changelist.stage',{basketId:id},'暂存篮子')}>暂存篮子</button><button onClick={()=>void write('changelist.stash',{basketId:id},'搁置篮子')}>转为 Stash</button></div>}
  </fieldset></details>
}
