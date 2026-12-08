import { useCallback, useEffect, useLayoutEffect, useRef, useState } from 'react'
import type { SourceLocation, Commit, Snapshot, WorkbenchClient } from './types'
import { errorMessage } from './types'
import './graph.css'

interface GraphRow extends Commit {
  foldedParents: number
  incoming: boolean
  through: number[]
  outgoing: number[]
}
interface Page { commits: GraphRow[]; cursor: string | null; workingTree: boolean }
interface Filters { search: string; author: string; reference: string; path: string; mode: string; term: string; since: string; until: string }
const none: Filters = {search:'', author:'', reference:'', path:'', mode:'', term:'', since:'', until:''}
const rowHeight = 38
const colors = ['#76bb8a', '#b694c4', '#8ab2d1', '#e4aa82', '#8ac1ad', '#d3c987']
const laneColor = (lane: number) => colors[lane % colors.length]

export function Graph({repo, client, selected, onSelect, location}: {
  location?: SourceLocation
  repo: Snapshot; client: WorkbenchClient; selected?: string; onSelect: (commit: Commit) => void
}) {
  const [smartlog, setSmartlog] = useState(true)
  const [draft, setDraft] = useState(none)
  const [filters, setFilters] = useState(none)
  useEffect(() => {
    if (!location) return
    const range = location.startLine ? String(location.startLine) + ',' + (location.endLine || location.startLine) : ''
    const next = {...none, path: range ? location.path : '', search: range ? '' : location.commit || '',
      reference: range ? 'HEAD' : '', mode: range ? 'L' : '', term: range}
    setSmartlog(false)
    setDraft(next)
    setFilters(next)
  }, [location])
  const [error, setError] = useState('')
  const [busy, setBusy] = useState(false)
  const [count, setCount] = useState(0)
  const [workspace, setWorkspace] = useState(false)
  const [showFiles, setShowFiles] = useState(false)
  const [top, setTop] = useState(0)
  const [height, setHeight] = useState(380)
  const viewport = useRef<HTMLDivElement>(null)
  const canvas = useRef<HTMLCanvasElement>(null)
  const frame = useRef(0)
  const rows = useRef<GraphRow[]>([])
  const generation = useRef(0)
  const cursor = useRef<string | null>(null)
  const active = useRef(false)
  const repoPath = repo.path
  const snapshotVersion = repo.historyVersion
  const close = useCallback((token: string | null) => {
    if (token) void client.request('history.query', {repoPath, cursor: token, close: true}).catch(() => {})
  }, [client, repoPath])

  const fetchPage = useCallback(async (token: string | null, epoch: number) => {
    if (active.current) return
    active.current = true
    setBusy(true)
    setError('')
    try {
      const page = await client.request<Page>('history.query', token ? {repoPath, cursor: token} : {
        repoPath, snapshotVersion, smartlog, search: filters.search, author: filters.author, reference: filters.reference,
        path: filters.path, since: filters.since, until: filters.until,
        pickaxe: filters.mode === 'S' || filters.mode === 'G' ? {mode: filters.mode, text: filters.term} : null,
        lineRange: filters.mode === 'L' ? filters.term : '',
      })
      if (generation.current !== epoch) { close(page.cursor); return }
      rows.current.push(...page.commits)
      cursor.current = page.cursor
      setCount(rows.current.length)
      setWorkspace(page.workingTree)
    } catch (reason) {
      if (generation.current === epoch) setError(errorMessage(reason))
    } finally {
      if (generation.current === epoch) { active.current = false; setBusy(false) }
    }
  }, [client, repoPath, snapshotVersion, smartlog, filters, close])

  useEffect(() => {
    const epoch = ++generation.current
    rows.current = []
    cursor.current = null
    active.current = false
    if (viewport.current) viewport.current.scrollTop = 0
    setTop(0); setCount(0); setWorkspace(false); setShowFiles(false)
    void fetchPage(null, epoch)
    return () => { generation.current++; close(cursor.current) }
  }, [repo, fetchPage, close])

  useLayoutEffect(() => {
    const element = viewport.current
    if (!element) return
    const observer = new ResizeObserver(() => setHeight(element.clientHeight))
    observer.observe(element)
    return () => { observer.disconnect(); cancelAnimationFrame(frame.current) }
  }, [])

  const offset = workspace ? 1 : 0
  const length = count + offset
  const first = Math.max(0, Math.min(length, top - 16))
  const last = Math.min(length, top + Math.ceil(height / rowHeight) + 17)
  const visible = rows.current.slice(Math.max(0, first - offset), Math.max(0, last - offset))
  const lanes = visible.reduce((max, r) => Math.max(max, r.lane ?? 0, ...r.through, ...r.outgoing), 0) + 1
  const width = Math.min(136, Math.max(32, lanes * 13 + 18))
  useEffect(() => {
    if (!error && !busy && cursor.current && last >= length - 70) void fetchPage(cursor.current, generation.current)
  }, [busy, error, fetchPage, length, last])

  useLayoutEffect(() => {
    const el = canvas.current
    if (!el) return
    const dpr = window.devicePixelRatio || 1
    const h = Math.max(1, (last - first) * rowHeight)
    const w = Math.ceil(width * dpr), pixels = Math.ceil(h * dpr)
    if (el.width !== w) el.width = w
    if (el.height !== pixels) el.height = pixels
    const ctx = el.getContext('2d')
    if (!ctx) return
    ctx.setTransform(dpr, 0, 0, dpr, 0, 0)
    ctx.clearRect(0, 0, width, h)
    const x = (lane: number) => 10 + lane * Math.min(13, (width - 19) / Math.max(1, lanes - 1))
    const half = rowHeight / 2
    for (let index = first; index < last; index++) {
      const y = (index - first) * rowHeight
      const row = rows.current[index - offset]
      const lane = row?.lane ?? 0
      ctx.lineWidth = 1.6
      ctx.beginPath()
      if (row?.incoming) { ctx.moveTo(x(lane), y); ctx.lineTo(x(lane), y + half) }
      ctx.strokeStyle = laneColor(lane)
      ctx.stroke()
      for (const through of row?.through ?? []) {
        ctx.strokeStyle = laneColor(through)
        ctx.beginPath(); ctx.moveTo(x(through), y); ctx.lineTo(x(through), y + rowHeight); ctx.stroke()
      }
      for (const target of row?.outgoing ?? (repo.head ? [0] : [])) {
        ctx.strokeStyle = laneColor(target)
        ctx.beginPath(); ctx.moveTo(x(lane), y + half)
        ctx.bezierCurveTo(x(lane), y + 31, x(target), y + 27, x(target), y + rowHeight)
        ctx.stroke()
      }
      ctx.fillStyle = laneColor(lane)
      ctx.beginPath(); ctx.arc(x(lane), y + half, row?.hash === selected ? 5 : 3.5, 0, Math.PI * 2); ctx.fill()
    }
  }, [count, selected, width, lanes, first, last, offset, repo.head])

  function field(key: keyof Filters, value: string) { setDraft(previous => ({...previous, [key]: value})) }
  return <section className="lg-smartlog" aria-label="提交关系图">
    <form className="lg-history-search" onSubmit={e => { e.preventDefault(); setFilters({...draft}) }}>
      <label><input type="checkbox" checked={smartlog} onChange={e => setSmartlog(e.target.checked)}/>Smartlog 聚焦</label>
      <input type="search" aria-label="提交说明或 SHA" placeholder="提交说明或 SHA" value={draft.search} onChange={e => field('search', e.target.value)}/>
      <button type="submit">检索</button>
      <details open={location ? true : undefined}><summary>筛选条件</summary><div className="lg-history-filters">
        <label>作者<input value={draft.author} onChange={e => field('author', e.target.value)} placeholder="姓名或邮箱"/></label>
        <label>分支 / 标签<input value={draft.reference} onChange={e => field('reference', e.target.value)} placeholder="HEAD"/></label>
        <label>文件 / 目录<input value={draft.path} onChange={e => field('path', e.target.value)}/></label>
        <label>开始日期<input type="date" value={draft.since} onChange={e => field('since', e.target.value)}/></label>
        <label>截止日期<input type="date" value={draft.until} onChange={e => field('until', e.target.value)}/></label>
        <label>代码溯源<select value={draft.mode} onChange={e => field('mode', e.target.value)}>
          <option value="">全部</option><option value="S">-S 字符串出现次数</option><option value="G">-G 变更行正则</option>
          <option value="L">-L 函数 / 行演进</option></select></label>
        {draft.mode && <label>{draft.mode === 'L' ? '行区间或函数' : '代码内容'}<input required value={draft.term}
          placeholder={draft.mode === 'L' ? '-L 12,32 或 :函数名' : ''} onChange={e => field('term', e.target.value)}/></label>}
        <button type="button" onClick={() => { setDraft(none); setFilters({...none}) }}>清除筛选</button>
      </div></details>
    </form>
    {error && <p role="alert">{error} <button type="button" onClick={() => setFilters({...filters})}>重新查询</button></p>}
    {showFiles && <ul className="lg-history-files">{repo.files.map(file => <li key={file.path}>{file.path}</li>)}</ul>}
    <div className="lg-graph-scroll" ref={viewport} data-history-count={count} tabIndex={0} aria-label="历史列表"
      onScroll={() => { if (!frame.current) frame.current = requestAnimationFrame(() => {
        frame.current = 0; setTop(Math.floor((viewport.current?.scrollTop ?? 0) / rowHeight))
      }) }}>
      <div className="lg-history" style={{height: length * rowHeight}}>
        <canvas ref={canvas} aria-hidden="true" style={{top:first * rowHeight, width, height:Math.max(1,(last-first)*rowHeight)}}/>
        {workspace && first === 0 && <button className="lg-graph-row" type="button" aria-expanded={showFiles} style={{top:0, paddingLeft:width}}
          onClick={() => setShowFiles(!showFiles)}><span>工作区</span><small>{repo.files.length} 项变更</small></button>}
        {visible.map((row, i) => <button type="button" key={row.hash} className="lg-graph-row" data-hash={row.hash}
          style={{top:(Math.max(first, offset)+i)*rowHeight, paddingLeft:width}}
          aria-pressed={row.hash === selected} onClick={() => onSelect(row)} title={row.message}>
          <span>{row.message || '无提交说明'}</span>{row.foldedParents > 0 &&
            <small title="已并入主干的旧远端侧支">折叠 {row.foldedParents} 支</small>}{row.refs.length > 0 && <small title={row.refs.join(' · ')}>{row.refs.join(' · ')}</small>}<code>{row.shortHash}</code>
        </button>)}
      </div>
      {!length && !error && <p className="lg-note" role="status">{busy ? '正在读取历史…' : '没有符合条件的提交。'}</p>}
    </div>
    {busy && count > 0 && <small role="status">正在读取下一页…</small>}
  </section>
}
