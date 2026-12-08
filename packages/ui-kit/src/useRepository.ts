import { useCallback, useEffect, useRef, useState } from 'react'
import { checkoutFor, errorMessage, type Execution, type Recovery, type Snapshot, type WorkbenchClient } from './types'

export function useRepository(client: WorkbenchClient, initialPath?: string) {
  const [repo, setRepo] = useState<Snapshot | null>(null)
  const [records, setRecords] = useState<Recovery[]>([])
  const [error, setError] = useState('')
  const [notice, setNotice] = useState('')
  const [busy, setBusy] = useState('')
  const running = useRef(false)
  const version = useRef(0)

  const readRecords = useCallback(async (repoPath: string, epoch: number) => {
    try {
      const next = await client.request<Recovery[]>('recovery.list', {repoPath})
      if (version.current === epoch) setRecords(next)
    } catch (e) {
      if (version.current === epoch) { setRecords([]); setError(errorMessage(e)) }
    }
  }, [client])

  const load = useCallback(async (repoPath: string, refresh = false) => {
    if (running.current || !repoPath.trim()) return
    const epoch = ++version.current
    setBusy(refresh ? '正在刷新仓库' : '正在打开仓库')
    setError('')
    setNotice('')
    try {
      const next = await client.request<Snapshot>(refresh ? 'repository.snapshot' : 'repository.open', {repoPath})
      if (epoch !== version.current) return
      setRepo(next)
      if (!refresh) setRecords([])
      await readRecords(next.path, epoch)
    } catch (e) {
      if (epoch === version.current) setError(errorMessage(e))
    } finally {
      if (epoch === version.current) setBusy('')
    }
  }, [client, readRecords])

  useEffect(() => {
    if (initialPath) void load(initialPath)
    return () => { ++version.current }
  }, [initialPath, load])

  const currentPath = repo?.path
  useEffect(() => {
    let live = true
    let timer: ReturnType<typeof setTimeout>
    let serial = 0
    const refresh = () => {
      if (!currentPath || !live) return
      if (running.current) {timer = setTimeout(refresh, 100); return}
      const epoch = version.current, request = ++serial
      void client.request<Snapshot>('repository.snapshot', {repoPath:currentPath}).then(next => {
        if (live && request === serial && !running.current && epoch === version.current) setRepo(next)
      }).catch(e => {if(live) setError(errorMessage(e))})
    }
    const off=client.subscribe?.((method,p) => {
      if(method==='repository.changed' && currentPath && p.repoPath===currentPath) {
        clearTimeout(timer); timer=setTimeout(refresh,20)
      }
    })
    return () => {live=false;clearTimeout(timer);off?.()}
  }, [client,currentPath])

  async function write(method: string, params: Record<string, unknown>, label: string) {
    if (!repo || busy || running.current) return false
    const epoch = ++version.current
    running.current = true
    setBusy(label)
    setError('')
    setNotice('')
    try {
      const input = {repoPath: repo.path, expected: checkoutFor(repo), ...params}
      if (!['plan.execute','recovery.rollback','rebase.execute','rebase.absorb','commit.extractPatch','sequencer.continue','sequencer.skip','sequencer.abort'].includes(method)) {
        const reply = await client.request<Snapshot>(method, input)
        if (method === 'oplog.undo') await readRecords(repo.path, epoch)
        let openError = ''
        if (method==='worktree.add' && params.openInHost) {
          try { await client.request('host.openWorktree',{repoPath:repo.path,path:reply.path}) }
          catch (error) { openError = '工作树已创建。宿主打开失败。' + errorMessage(error) }
        }
        const next = Array.isArray(reply?.files) && reply?.path ? reply : await client.request<Snapshot>('repository.snapshot', {repoPath:repo.path})
        if (version.current === epoch) { setRepo(next); setNotice(label + '完成'); if (openError) setError(openError) }
      } else {
        const result = await client.request<Execution>(method, input)
        if (version.current !== epoch) return false
        if (result.snapshot) setRepo(result.snapshot)
        await readRecords(repo.path, epoch)
        if (!result.ok) throw new Error([result.message, result.warning].filter(Boolean).join(' · '))
        setNotice([result.message, result.warning].filter(Boolean).join(' · '))
      }
      return true
    } catch (e) {
      if (version.current === epoch) setError(errorMessage(e))
      return false
    } finally {
      running.current = false
      if (version.current === epoch) setBusy('')
    }
  }
  return {repo, records, busy, error, notice, load, write, setError}
}
