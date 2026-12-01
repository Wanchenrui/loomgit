import { useEffect, useState } from 'react'
import { DiffPane } from './DiffPane'
import { errorMessage, type Commit, type DiffResult, type Snapshot, type WorkbenchClient } from './types'

interface FileSummary { path: string; originalPath?: string; status: string; added: number | null; removed: number | null }

export function CommitDiff({client, repo, commit}: {client: WorkbenchClient; repo: Snapshot; commit: Commit}) {
  const [files, setFiles] = useState<FileSummary[]>([])
  const [path, setPath] = useState('')
  const [error, setError] = useState('')
  useEffect(() => {
    let active = true
    client.request<DiffResult & {files: FileSummary[]}>('repository.diff', {repoPath: repo.path, request: {kind: 'commit-files', hash: commit.hash}})
      .then((result) => {
        if (result.ok === false) throw new Error(result.message)
        if (active) setFiles(result.files)
      })
      .catch((e) => { if (active) setError(errorMessage(e)) })
    return () => { active = false }
  }, [client, repo.path, commit.hash])
  const file = files.find((entry) => entry.path === path)
  return <>
    {error && <p className="lg-note" role="alert">{error}</p>}
    {files.length > 0 && <label className="lg-file-filter">变更文件
      <select value={path} onChange={(e) => setPath(e.target.value)}>
        <option value="">全部文件（{files.length}）</option>
        {files.map((item) => <option key={item.path} value={item.path}>{item.status} · {item.path} {item.added === null ? '二进制' : '+' + item.added + ' / −' + item.removed}</option>)}
      </select></label>}
    <DiffPane key={path} client={client} repo={repo} request={{kind: 'commit', hash: commit.hash, ...(file && {path: file.path, originalPath: file.originalPath})}}
      name={path || commit.shortHash}/>
  </>
}
