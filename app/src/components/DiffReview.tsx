import { useMemo, useRef, useState } from 'react'
import './diff.css'
import { ChevronDown, ChevronLeft, ChevronRight, Columns2, FileCode2, List, Rows3, Search } from 'lucide-react'
import { changedSpan, pairLines, parsePatch, type PatchLine } from '@/lib/diff'
import type { DiffFile, DiffResult } from '@/types/git'

const statusNames: Record<string, string> = { A: '新增', M: '修改', D: '删除', R: '重命名', C: '复制', T: '类型变更' }

export function FileNavigator({ files, visible, current, query, onQuery, onSelect }: {
  files: DiffFile[]; visible: DiffFile[]; current?: string; query: string
  onQuery: (query: string) => void; onSelect: (path: string) => void
}) {
  return <nav className="diff-files" aria-label="变更文件">
    <div className="diff-files-head">
      <h3>变更文件 <span>{query ? visible.length + ' / ' : ''}{files.length}</span></h3>
      <label className="diff-search"><Search size={15} />
        <input type="search" aria-label="筛选文件路径" placeholder="筛选文件路径" value={query} onChange={e => onQuery(e.target.value)} />
      </label>
    </div>
    <div className="diff-file-list">{visible.map(file => {
      const slash = file.path.lastIndexOf('/')
      return <button type="button" key={file.path} aria-current={current === file.path ? 'true' : undefined}
        title={[file.originalPath, file.path].filter(Boolean).join(' → ')} onClick={() => onSelect(file.path)}>
        <span className={'diff-status status-' + file.status} aria-label={statusNames[file.status]}>{file.status}</span>
        <span className="diff-file-name"><strong>{file.path.slice(slash + 1)}</strong>{slash >= 0 && <small>{file.path.slice(0, slash)}</small>}</span>
        <span className="diff-counts">{file.added === null ? '二进制' : <><b>+{file.added}</b><i>−{file.removed}</i></>}</span>
      </button>
    })}{!visible.length && <p className="diff-note">没有匹配的文件</p>}</div>
  </nav>
}

function LineCode({ line, other }: { line: PatchLine; other?: PatchLine }) {
  const span = other && line.sign !== ' ' ? changedSpan(line.text, other.text) : null
  return <><span className="diff-sign" aria-hidden="true">{line.sign}</span><code>{span
    ? <>{line.text.slice(0, span[0])}<mark>{line.text.slice(span[0], span[1])}</mark>{line.text.slice(span[1])}</>
    : line.text}{line.noNewline && <small className="diff-eol">文件末尾无换行</small>}</code></>
}

function lineClass(line?: PatchLine) {
  return line?.sign === '+' ? ' added' : line?.sign === '-' ? ' removed' : line ? '' : ' absent'
}

function SplitCell({ line, other, right }: { line?: PatchLine; other?: PatchLine; right?: boolean }) {
  return <div className={'diff-cell' + lineClass(line)}>{line && <>
    <span className="diff-number">{right ? line.after : line.before}</span><LineCode line={line} other={other} />
  </>}</div>
}

function HunkLines({ lines, split }: { lines: PatchLine[]; split: boolean }) {
  const [limit, setLimit] = useState(350)
  const pairs = useMemo(() => split ? pairLines(lines) : [], [lines, split])
  const count = split ? pairs.length : lines.length
  return <>
    {split ? <><div className="diff-versions"><span>修改前</span><span>修改后</span></div>
      {pairs.slice(0, limit).map(({ left, right }, i) => <div className="diff-pair" key={i}>
        <SplitCell line={left} other={right} /><SplitCell line={right} other={left} right />
      </div>)}</> : lines.slice(0, limit).map((line, i) => <div key={i} className={'diff-unified' + lineClass(line)}>
        <span className="diff-number">{line.before}</span><span className="diff-number">{line.after}</span><LineCode line={line} />
      </div>)}
    {count > limit && <button className="diff-more" onClick={() => setLimit(limit + 350)}>显示后续 {Math.min(count - limit, 350)} 行 <ChevronDown size={14} /></button>}
  </>
}

export function DiffMessage({ result, empty }: { result?: DiffResult; empty: string }) {
  if (result && !result.ok) return <p className="diff-note form-error" role="alert">{result.diagnosis?.evidence || result.message}</p>
  return <p className="diff-note" role="status">{result ? empty : '正在读取差异…'}</p>
}

export function DiffReview({ file, path, result, split, onSplit, onExpand, onShowFiles }: {
  file?: DiffFile; path: string; result?: DiffResult; split: boolean; onSplit: (split: boolean) => void; onExpand?: () => void; onShowFiles?: () => void
}) {
  const patch = useMemo(() => parsePatch(result?.text ?? ''), [result?.text])
  const [index, setIndex] = useState(0)
  const [hunkLimit, setHunkLimit] = useState(16)
  const scroller = useRef<HTMLDivElement>(null)
  const jumpTop = useRef<number | null>(null)
  const hasHunks = patch.hunks.length > 0

  function jump(next: number) {
    setIndex(next)
    setHunkLimit(limit => Math.max(limit, next + 1))
    requestAnimationFrame(() => {
      const pane = scroller.current
      const section = pane?.querySelector<HTMLElement>('[data-hunk="' + next + '"]')
      if (pane && section) {
        pane.scrollTop = section.offsetTop
        jumpTop.current = pane.scrollTop
      }
    })
  }

  function trackScroll() {
    const pane = scroller.current
    if (!pane || jumpTop.current === pane.scrollTop) return
    jumpTop.current = null
    const sections = pane.querySelectorAll<HTMLElement>('[data-hunk]')
    let current = 0
    for (let i = 1; i < sections.length && sections[i].offsetTop <= pane.scrollTop + 1; i++) current = i
    setIndex(current)
  }
  return <section className="diff-review" aria-label="文件内容差异">
    <div className="diff-file-head">
      {onShowFiles && <button className="diff-mobile-files" onClick={onShowFiles}><List size={16} />文件</button>}
      <FileCode2 size={17} />
      <div className="diff-current"><strong>{path}</strong>{file?.originalPath && <small>原路径 {file.originalPath}</small>}</div>
      {file && <span className="diff-type">{statusNames[file.status] || file.status}</span>}
    </div>
    {hasHunks && <div className="diff-tools">
      <div className="diff-mode" role="group" aria-label="对照方式">
        <button aria-pressed={!split} onClick={() => onSplit(false)}><Rows3 size={14} />行内</button>
        <button aria-pressed={split} onClick={() => onSplit(true)}><Columns2 size={14} />并排</button>
      </div>
      <div className="diff-hunks" aria-label="变更块导航">
        <button aria-label="上一个变更块" disabled={!index} onClick={() => jump(index - 1)}><ChevronLeft size={16} /></button>
        <span>变更块 {index + 1} / {patch.hunks.length}</span>
        <button aria-label="下一个变更块" disabled={index + 1 >= patch.hunks.length} onClick={() => jump(index + 1)}><ChevronRight size={16} /></button>
      </div>
    </div>}
    {result?.truncated && <div className="diff-truncated" role="status">
      {onExpand ? <>当前预览为前 10 万个字符。<button onClick={onExpand}>展开大文件</button></> : '已达到单文件显示上限（100 万个字符）。'}
    </div>}
    <div className="diff-code-scroll" ref={scroller} onScroll={trackScroll} tabIndex={0} aria-label="差异代码">
      {(!result?.ok || !result.text) && <DiffMessage result={result} empty="此范围没有差异。" />}
      {patch.metadata && <pre className="diff-meta">{patch.metadata}</pre>}
      {patch.hunks.slice(0, hunkLimit).map((hunk, n) => <div data-hunk={n} key={n}>
        <div className="diff-hunk-header" data-current={index === n}><code>{hunk.header}</code></div>
        <HunkLines lines={hunk.lines} split={split} />
      </div>)}
      {hunkLimit < patch.hunks.length && <button className="diff-more" onClick={() => setHunkLimit(hunkLimit + 16)}>显示后续变更块 <ChevronDown size={14} /></button>}
    </div>
  </section>
}
