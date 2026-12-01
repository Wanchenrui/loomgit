import { StrictMode, useLayoutEffect, useState } from 'react'
import { createRoot } from 'react-dom/client'
import { invoke, isTauri } from '@tauri-apps/api/core'
import { listen } from '@tauri-apps/api/event'
import { open } from '@tauri-apps/plugin-dialog'
import { Workbench, type WorkbenchClient } from '@loomgit/ui-kit'

type Reply<T> = { id: number; result: T; error?: { code: number; message: string } }
type InitialOpen = { path: string; response?: Reply<unknown> }
let sequence = 0
let firstOpen: InitialOpen | null = null
let ready: Promise<string | undefined> | undefined

function result<T>(reply: Reply<T>, id: number): T {
  if (reply.id !== id) throw new Error('RPC 响应序号不匹配。')
  if (reply.error) throw new Error(reply.error.message)
  return reply.result
}

const client: WorkbenchClient = {
  subscribe(listener) {
    if (!isTauri()) return () => {}
    const ready=listen<{method:string;params:Record<string,unknown>}>('loomgit-notification', e=>listener(e.payload.method,e.payload.params))
    return () => { void ready.then(off=>off()) }
  },
  async request<T>(method: string, params: Record<string, unknown>) {
    if (!isTauri()) throw new Error('请在 LoomGit 桌面窗口打开本地 Git 仓库。')
    if (method === 'repository.open' && firstOpen?.response && params.repoPath === firstOpen.path) {
      const { response } = firstOpen
      firstOpen = null
      return result(response as Reply<T>, 0)
    }
    const id = ++sequence
    return result(await invoke<Reply<T>>('rpc', { frame: { jsonrpc: '2.0', id, method, params } }), id)
  },
}

const chooseDirectory = () => open({
  title: '选择 Git 仓库目录',
  directory: true,
  multiple: false,
})

function DesktopApp() {
  const [path, setPath] = useState<string>()
  useLayoutEffect(() => {
    performance.mark('loomgit.react-commit')
    if (isTauri()) {
      ready ??= invoke<InitialOpen | null>('workbench_ready').then(open => {
        firstOpen = open
        return open?.path
      })
      void ready.then(setPath).catch(console.error)
    }
  }, [])
  return <Workbench client={client} initialPath={path} chooseDirectory={isTauri() ? chooseDirectory : undefined} />
}

createRoot(document.getElementById('root')!).render(<StrictMode><DesktopApp /></StrictMode>)
