import { useEffect, useMemo, useRef, useState } from 'react'
import type { Snapshot, WorkbenchClient, WriteAction } from './types'
import { errorMessage } from './types'
import './merge.css'

interface Image { present: boolean; text: string | null; mode: string | null }
interface Block { id: number; startLine: number; endLine: number; ours: string; theirs: string; base: string | null }
interface Sequence { operation: string; step: number; total: number; id: string; canSkip: boolean }
interface Inspection {
  path?: string; fileSha?: string; base?: Image; ours?: Image; theirs?: Image; work?: Image
  blocks?: Block[]; encoding?: string; editable?: boolean; sequencer: Sequence | null; rerere: boolean
}
type Choice = 'ours' | 'base' | 'theirs' | 'edited' | 'magic' | 'working' | 'delete'
const unmerged = new Set(['UU', 'AA', 'AU', 'UA', 'DU', 'UD', 'DD'])
const sides = ['ours', 'base', 'theirs'] as const
const title = { ours: 'Ours', base: 'Base', theirs: 'Theirs' }
const rows = (s: string) => s.match(/[^\n]*\n|[^\n]+$/g) ?? []

export function MergeStudio({ repo, path, client, busy, write }: {
  repo: Snapshot; path?: string; client: WorkbenchClient; busy: boolean; write: WriteAction
}) {
  const paths = repo.files.filter(f => unmerged.has(f.index + f.workingDir)).map(f => f.path)
  const [selected, setSelected] = useState(path)
  const active = paths.includes(selected ?? '') ? selected : paths.includes(path ?? '') ? path : paths[0]
  const [inspection, setInspection] = useState<Inspection>()
  const [draft, setDraft] = useState('')
  const [choice, setChoice] = useState<Choice>('working')
  const [busyRead, setBusyRead] = useState(false)
  const [notice, setNotice] = useState('')
  const [remember, setRemember] = useState<boolean>()
  const [abort, setAbort] = useState(false)
  const [refresh, setRefresh] = useState(0)
  const reviewed = useRef('')
  const generation = useRef(0)
  useEffect(() => { setSelected(path) }, [path, repo.path])
  useEffect(() => {
    reviewed.current = ''
    setInspection(undefined); setDraft(''); setNotice(''); setAbort(false); setRemember(undefined)
  }, [repo.path, active, refresh])
  useEffect(() => {
    let live = true
    const generationAtStart = ++generation.current
    setBusyRead(false)
    void client.request<Inspection>('merge.inspect', { repoPath: repo.path, path: active }).then(next => {
      if (!live || generation.current !== generationAtStart) return
      if (next.fileSha && reviewed.current && reviewed.current !== next.fileSha) {
        setNotice('工作区或索引已变化。重新读取后可核对最新冲突。')
        return
      }
      if (next.fileSha !== reviewed.current) { setDraft(next.work?.text ?? ''); setChoice('working') }
      reviewed.current = next.fileSha ?? ''
      setInspection(next)
    }).catch(async error => {
      if (!live) return
      setNotice(errorMessage(error))
      if (active) {
        try {
          const summary = await client.request<Inspection>('merge.inspect', {repoPath: repo.path})
          if (live) setInspection(summary)
        } catch (reason) { if (live) setNotice(errorMessage(reason)) }
      }
    })
    return () => { live = false }
  }, [client, repo, active, refresh])

  const chunks = useMemo(() => {
    const lines = rows(inspection?.work?.text ?? '')
    return (inspection?.blocks ?? []).map(block => ({...block, source: lines.slice(block.startLine, block.endLine).join('')}))
  }, [inspection])
  const sequence = inspection?.sequencer
  const writable = !busy && !busyRead && inspection?.path === active && !!inspection?.fileSha
  const rerere = remember ?? inspection?.rerere ?? false
  async function magic() {
    const current = generation.current
    setBusyRead(true); setNotice('')
    try {
      const result = await client.request<{resolved: boolean; partial?: boolean; text: string; message: string}>('merge.magicWand', {
        repoPath: repo.path, path: active, fileSha: inspection?.fileSha,
      })
      if (generation.current !== current) return
      setNotice(result.message)
      if (result.resolved || result.partial) { setDraft(result.text); setChoice(result.resolved ? 'magic' : 'edited') }
    } catch (error) { if (generation.current === current) setNotice(errorMessage(error)) }
    finally { if (generation.current === current) setBusyRead(false) }
  }
  function take(block: Block & {source: string}, side: 'ours' | 'base' | 'theirs') {
    const source = block.source
    const pos = draft.indexOf(source)
    if (!source || pos < 0 || draft.indexOf(source, pos + 1) >= 0) {
      setNotice('此块内容已编辑或有相同标记，请在结果窗格确认。'); return
    }
    setDraft(draft.slice(0, pos) + (block[side] ?? '') + draft.slice(pos + source.length))
    setChoice('edited'); setNotice('')
  }
  function sequenceAction(action: string) {
    setAbort(false)
    void write('sequencer.' + action, {sequenceId: sequence?.id, rerere}, '执行序列操作')
  }
  return <section className="lg-merge" aria-label="三方合并工作台">
    <header className="lg-canvas-title"><div><h2>合并工作台</h2>{active && <small>{active} · {inspection?.encoding}</small>}</div>
      {paths.length > 1 && <select aria-label="冲突文件" value={active} onChange={e => setSelected(e.target.value)}>{paths.map(p => <option key={p}>{p}</option>)}</select>}
    </header>
    {sequence && <div className="lg-merge-bar"><strong>{sequence.operation} · {sequence.step} / {sequence.total}</strong>
      <button disabled={busy || paths.length > 0} onClick={() => sequenceAction('continue')}>Continue</button>
      {sequence.canSkip && <button disabled={busy} onClick={() => sequenceAction('skip')}>Skip</button>}
      <button disabled={busy} onClick={() => setAbort(true)}>Abort &amp; Rollback</button>
      {abort && <><button onClick={() => sequenceAction('abort')}>确认中止并恢复</button><button onClick={() => setAbort(false)}>取消</button></>}
    </div>}
    <div className="lg-merge-bar"><label><input type="checkbox" checked={rerere} onChange={e => setRemember(e.target.checked)}/> 记忆冲突解决方式（rerere）</label>
      <button disabled={busy || busyRead} onClick={() => setRefresh(n => n + 1)}>重新读取</button>
      {active && <button disabled={!writable || !inspection?.editable} onClick={() => void magic()}>语法魔杖</button>}
      {active && rerere && <button disabled={!writable} onClick={() => void write('merge.resolve',
        {path: active, fileSha: inspection?.fileSha, choice: 'reuse', rerere: true}, '复用冲突记忆')
        .then(ok => { if (ok) setRefresh(n => n + 1) })}>复用已有记忆</button>}
    </div>
    {notice && <p role="status">{notice}</p>}
    {active && inspection?.path === active && <><div className="lg-merge-grid">{sides.map(side => {
      const image = inspection[side]
      return <section key={side}><header><strong>{title[side]}</strong>
        <button disabled={!writable} onClick={() => { setDraft(image?.text ?? ''); setChoice(side) }}>{image?.present ? '采用此版本' : '采用删除'}</button></header>
        <pre>{!image?.present ? '此阶段没有文件' : image.text ?? '二进制文件'}</pre></section>
    })}
      <section><header><strong>Result</strong><button className="lg-primary" disabled={!writable}
        onClick={() => void write('merge.resolve', {path: active, fileSha: inspection.fileSha, choice, text: draft, rerere}, '标记解决')}>标记解决</button></header>
        {inspection.editable ? <textarea aria-label="合并结果" spellCheck={false} value={draft} onChange={e => { setDraft(e.target.value); setChoice('edited') }}/>
          : <pre>{choice === 'delete' ? '删除文件' : '已选择 ' + choice}</pre>}</section></div>
      {!!chunks.length && <div className="lg-merge-blocks">{chunks.filter(block => draft.includes(block.source)).map((block, i) =>
        <div className="lg-merge-bar" key={block.id}><span>冲突块 {i + 1} · 行 {block.startLine + 1}–{block.endLine}</span>
          {sides.filter(s => block[s] !== null).map(s => <button key={s} disabled={!writable} onClick={() => take(block, s)}>采用 {title[s]}</button>)}
        </div>)}</div>}
    </>}
  </section>
}
