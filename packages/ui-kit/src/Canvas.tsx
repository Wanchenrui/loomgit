import { useState as useEditorState } from 'react'
import { FileDiff, GitBranch, GitCommitHorizontal, History, Layers2 } from 'lucide-react'
import { canRestore, recoveryLabel, type Row } from './items'
import { DiffPane } from './DiffPane'
import { Graph } from './Graph'
import { Assets, Bisect } from './Assets'
import { MergeStudio } from './MergeStudio'
import { RebaseBoard } from './RebaseBoard'
import { CommitDiff } from './CommitDiff'
import type { Basket, Commit, WriteAction, Section, Snapshot, WorkbenchClient } from './types'

const empty: Record<Section, [string, string]> = {
  changes: ['工作区干净', '修改文件后刷新，即可逐个查看差异。'],
  branches: ['尚无分支', '添加首个提交后查看本地分支。'],
  history: ['尚无提交', '暂存文件并提交后，在这里查看提交历史。'],
  shelves: ['没有搁置或工作树记录', '这里列出当前仓库的搁置和关联工作树。'],
  recovery: ['尚无操作快照', '执行操作组合后，在这里检查保护引用与恢复记录。'],
  collaboration: ['协同与插件', '选择评审与流水线或本地插件。'],
}
export function Canvas({repo, location, row, section, client, busy, write, baskets, onStage, onCommit, onRestore}: {
  location?: import('./types').SourceLocation
  repo: Snapshot; write:WriteAction; baskets:Basket[]; row?: Row; section: Section; client: WorkbenchClient; busy: boolean; onStage: () => void; onCommit: (commit: Commit) => void; onRestore: () => void
}) {
  if (section==='changes' && (repo.hasConflicts || repo.operationInProgress)) {
    const file = row && 'file' in row.target ? row.target.file : undefined
    const path = file && /^(DD|AU|UD|UA|DU|AA|UU)$/.test(file.index+file.workingDir) ? file.path : undefined
    return <MergeStudio repo={repo} client={client} busy={busy} write={write} path={path}/>
  }
  if (section==='shelves') return <Assets repo={repo} client={client} write={write} busy={busy} row={row}/>
  if (!row) return <div className="lg-empty"><Layers2/><h2>{empty[section][0]}</h2><p>{empty[section][1]}</p></div>
  const t = row.target
  if (t.kind === 'worktree' || t.kind === 'staged') return <>
    <header className="lg-canvas-title"><div><div className="lg-context"><FileDiff/>{row.group} / 文件差异</div><h2>{t.file.path}</h2>{t.file.originalPath && <small>原路径 {t.file.originalPath}</small>}</div>
      <button className="lg-primary" disabled={busy} onClick={onStage}>{t.kind === 'staged' ? '取消暂存' : '暂存文件'}<kbd>Space</kbd></button></header>
    {t.file.pointerChanged && <p className="lg-warning">子模块指针已偏移。请在“搁置与工作树 → 子模块”中核对父仓索引和检出提交。</p>}
    <div className="lg-file-tools"><select aria-label="将文件移入篮子" disabled={busy} value="" onChange={e=>{if(e.target.value)void write('changelist.assign',{path:t.file.path,basketId:e.target.value},'移动文件')}}><option value="">将文件移入篮子</option>{baskets.map(b=><option key={b.id} value={b.id}>{b.name}</option>)}</select>
      {client.editor && <EditorActions client={client} repo={repo} path={t.file.path} revision={t.kind === 'staged' ? 'HEAD' : 'INDEX'}/>}
      {t.kind==='worktree' && <button disabled={busy} onClick={()=>void write('repository.applyPatch',{path:t.file.path,scope:'discard'},'丢弃到回收站')}>丢弃文件</button>}</div>
    <DiffPane write={write} baskets={baskets} busy={busy} client={client} repo={repo} request={{kind: t.kind, path: t.file.path}} name={t.file.path}/>
  </>
  if (t.kind === 'branch' || t.kind === 'commit') {
    const hash = t.kind === 'branch' ? t.branch.hash : t.commit.hash
    const commit = t.kind === 'commit' ? t.commit : repo.commits.find((node) => node.hash === hash)
    return <><header className="lg-canvas-title"><div><div className="lg-context">{t.kind === 'branch' ? <GitBranch/> : <GitCommitHorizontal/>}{row.group}</div>
      <h2>{row.label}</h2>{hash && <code>{hash}</code>}</div></header>
      {commit && <dl className="lg-details"><dt>作者</dt><dd>{commit.author}</dd><dt>时间</dt><dd>{commit.date}</dd>
        <dt>父提交</dt><dd>{commit.parents.map((p) => p.slice(0, 8)).join(' · ') || '根提交'}</dd></dl>}
      <Graph location={location} repo={repo} client={client} selected={hash} onSelect={onCommit}/>
      <Bisect repo={repo} client={client} busy={busy} write={write}/>
      <RebaseBoard repo={repo} client={client} busy={busy} write={write} selected={hash}/>
      {t.kind === 'commit' && <CommitDiff client={client} repo={repo} commit={t.commit}/>}
    </>
  }
  if (t.kind==='trash') return <><h2>{t.entry.path}</h2><p>{t.entry.encoding} · {t.entry.createdAt}</p><button disabled={busy} onClick={()=>void write('trash.restore',{trashId:t.entry.id},'恢复原文件')}>恢复原文件</button></>
  if (t.kind === 'record') return <><header className="lg-canvas-title"><div><div className="lg-context"><History/>{recoveryLabel(t.record.status)}</div>
    <h2>{t.record.title}</h2><small>{t.record.createdAt}</small></div>
    {canRestore(t.record) && <button disabled={busy} onClick={onRestore}>核对并恢复</button>}</header>
    <p>{t.record.summary}</p><dl className="lg-details"><dt>分支</dt><dd>{t.record.branch || '分离的 HEAD'}</dd>
    <dt>起始提交</dt><dd><code>{t.record.preHead || '尚无提交'}</code></dd>{t.record.backupRef && <><dt>保护引用</dt><dd><code>{t.record.backupRef}</code></dd></>}</dl>
    <h3>执行记录</h3><pre className="lg-raw">{t.record.commands.join('\n') || '尚无命令记录'}</pre></>
  if (t.kind === 'reflog') return <><header className="lg-canvas-title"><div><div className="lg-context"><History/>{t.entry.selector}</div>
    <h2>{t.entry.summary}</h2><code>{t.entry.hash}</code></div></header>
    <DiffPane client={client} repo={repo} request={{kind: 'commit', hash: t.entry.hash}} name={t.entry.shortHash}/></>
  if (t.kind === 'remote') return <><h2>{row.label}</h2><dl className="lg-details"><dt>远端地址</dt><dd><code>{t.url}</code></dd></dl></>
}

function EditorActions({client, repo, path, revision}: {client: WorkbenchClient; repo: Snapshot; path: string; revision: string}) {
  const [error, setError] = useEditorState('')
  const [line, setLine] = useEditorState(1)
  async function open(method: string) {
    setError('')
    try { await client.request(method, {repoPath: repo.path, path, line, column: 1, revision}) }
    catch (e) { setError(e instanceof Error ? e.message : String(e)) }
  }
  return <>
    <input type="number" min={1} aria-label="源文件行号" style={{width: '6em'}} value={line} onChange={e => setLine(Math.max(1, Number(e.target.value)))}/>
    <button onClick={() => void open('host.openFile')}>打开源文件</button>
    <button onClick={() => void open('host.openCompare')}>原生对比</button>
    {error && <span role="alert">{error}</span>}
  </>
}
