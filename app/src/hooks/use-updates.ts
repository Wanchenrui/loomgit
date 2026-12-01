import { useEffect, useState } from 'react'
import type { UpdateState } from '@/types/updates'

export function useUpdates() {
  const bridge = window.loomGit
  const [update, setUpdate] = useState<UpdateState | null>(null)
  const [updateError, setUpdateError] = useState('')

  useEffect(() => {
    if (!bridge) return
    let changed = false
    let mounted = true
    const unsubscribe = bridge.onUpdateState((state) => {
      changed = true
      setUpdate(state)
    })
    void bridge.getUpdateState().then((state) => {
      if (mounted && !changed) setUpdate(state)
    }).catch(() => { if (mounted) setUpdateError('暂时无法读取更新状态。') })
    return () => { mounted = false; unsubscribe() }
  }, [bridge])

  async function run(action?: () => Promise<UpdateState>) {
    if (!action) return
    setUpdateError('')
    try { setUpdate(await action()) }
    catch { setUpdateError('更新操作未完成，请重试。') }
  }

  return {
    update,
    updateError,
    check: () => run(bridge?.checkForUpdates),
    download: () => run(bridge?.downloadUpdate),
    install: () => run(bridge?.installUpdate),
  }
}
