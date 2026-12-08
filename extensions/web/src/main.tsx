import React from 'react'
import { createRoot } from 'react-dom/client'
import { Workbench, type WorkbenchClient } from '@loomgit/ui-kit'

type Params = Record<string, unknown>
type Frame = {id?: number; method?: string; params?: Params; error?: {message: string}; result?: unknown}
type Host = {postMessage(message: unknown): void}
declare function acquireVsCodeApi(): Host
declare global { interface Window { loomgitRepo?: string } }

const config = new URLSearchParams(location.hash.slice(1))
const vscode = typeof acquireVsCodeApi === 'function' ? acquireVsCodeApi() : undefined
const repoPath = window.loomgitRepo ?? config.get('repoPath') ?? undefined
if (config.size) history.replaceState(null, '', location.pathname + location.search)
document.documentElement.dataset.theme = config.get('theme') ?? ''
const pending = new Map<number, {resolve: (value: unknown) => void; reject: (error: Error) => void}>()
const listeners = new Set<(method: string, params: Params) => void>()
let sequence = 0
let send: (frame: Frame) => Promise<void>

function host(method: string, params: Params = {}) {
  if (vscode) vscode.postMessage({method, params})
  else void fetch('/host/event', {method: 'POST', headers: {'Content-Type':'application/json', Authorization:'Bearer ' + config.get('token')}, body: JSON.stringify({method, params})}).catch(console.error)
}
function receive(frame: Frame) {
  if (frame.id !== undefined) {
    const call = pending.get(frame.id)
    pending.delete(frame.id)
    if (frame.error) call?.reject(new Error(frame.error.message))
    else call?.resolve(frame.result)
  } else if (frame.method) {
    const params = frame.params ?? {}
    if (frame.method === 'repository.changed') host(frame.method, params)
    for (const listener of listeners) listener(frame.method, params)
  }
}
const client: WorkbenchClient = {
  editor: true,
  languageModel: Boolean(vscode),
  subscribe(listener) { listeners.add(listener); return () => listeners.delete(listener) },
  async request<T>(method: string, params: Params) {
    if (!vscode && (method === 'host.openFile' || method === 'host.openCompare')) {
      const opened = await fetch('/host/event', {method:'POST', headers:{'Content-Type':'application/json', Authorization:'Bearer ' + config.get('token')},
        body: JSON.stringify({method, params})})
      if (!opened.ok) throw new Error('宿主无法打开文件。')
      return undefined as T
    }
    const id = ++sequence
    const response = await new Promise<unknown>((resolve, reject) => {
      pending.set(id, {resolve, reject})
      send({id, method, params}).catch(error => {pending.delete(id); reject(error)})
    })
    if ((method === 'repository.open' || method === 'repository.snapshot') && response) {
      const snapshot = response as {path:string; files:{path:string}[]}
      if (method === 'repository.open' && config.has('history')) {
        const params = JSON.parse(config.get('history')!)
        config.delete('history')
        receive({method: 'host.history', params})
      }
      host('host.status', {repoPath:snapshot.path, paths:snapshot.files.map(f=>f.path)})
    }
    if (!vscode && method === 'host.openWorktree') {
      const opened = await fetch('/host/event', {method:'POST', headers:{'Content-Type':'application/json', Authorization:'Bearer ' + config.get('token')},
        body:JSON.stringify({method,params:response})})
      if (!opened.ok) throw new Error('宿主无法打开这个工作树。')
    }
    return response as T
  }
}
async function connect() {
  if (vscode) {
    window.addEventListener('message', event => receive(event.data))
    send = async frame => vscode.postMessage({jsonrpc:'2.0', ...frame})
  } else {
    const raw = config.get('key') ?? ''
    if (!/^[a-f0-9]{64}$/i.test(raw)) throw new Error('宿主握手密钥无效。')
    const bytes = Uint8Array.from(raw.match(/../g)!, value => parseInt(value, 16))
    const key = await crypto.subtle.importKey('raw', bytes, 'AES-GCM', false, ['encrypt','decrypt'])
    const socket = new WebSocket('ws://127.0.0.1:' + config.get('port') + '/rpc', 'loomgit.' + config.get('token'))
    socket.binaryType = 'arraybuffer'
    let incoming = Promise.resolve()
    socket.onmessage = event => {
      incoming = incoming.then(async () => {
        const data = new Uint8Array(event.data)
        const json = await crypto.subtle.decrypt({name:'AES-GCM',iv:data.slice(0,12)},key,data.slice(12))
        receive(JSON.parse(new TextDecoder().decode(json)))
      }).catch(() => socket.close(1008))
    }
    await new Promise<void>((resolve,reject) => {socket.onopen = () => resolve(); socket.onerror = () => reject(new Error('无法连接本地守护进程。'))})
    socket.onclose = () => {for (const call of pending.values()) call.reject(new Error('守护进程连接已关闭。')); pending.clear()}
    send = async frame => {
      const iv = crypto.getRandomValues(new Uint8Array(12))
      const json = new TextEncoder().encode(JSON.stringify({jsonrpc:'2.0', ...frame}))
      const body = await crypto.subtle.encrypt({name:'AES-GCM',iv},key,json)
      const packet = new Uint8Array(12 + body.byteLength)
      packet.set(iv); packet.set(new Uint8Array(body),12); socket.send(packet)
    }
  }
  await client.request('initialize', {})
}
window.addEventListener('keydown', e => {if (e.key === 'Escape' && !e.defaultPrevented) host('host.escape')})
const root = createRoot(document.getElementById('root')!)
void connect().then(() => root.render(<Workbench client={client} initialPath={repoPath}/>))
  .catch(error => root.render(<p role="alert">{String(error.message)}</p>))
