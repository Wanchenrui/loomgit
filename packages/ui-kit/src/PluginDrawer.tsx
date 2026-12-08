import { useEffect, useState } from 'react'
import { Assistant } from './Assistant'
import { errorMessage, type Basket, type DraftStep, type WorkbenchClient } from './types'
import './forge.css'

interface Plugin {
  id: string
  name: string
  source: 'builtin' | 'global' | 'repository'
  capabilities: string[]
  enabled: boolean
  trusted: boolean
  executable: boolean
  patterns: string[]
}

const sources = {builtin: '随包内置', global: '当前用户', repository: '当前仓库'}

export function PluginDrawer({repoPath, client, preview, baskets}: {repoPath: string; client: WorkbenchClient; preview: (steps: DraftStep[]) => void; baskets: Basket[]}) {
  const [path, setPath] = useState('')
  async function install(remove?: string) {
    setPending(true)
    setError('')
    try {
      const result = await client.request<Plugin[]>(remove ? 'plugin.uninstall' : 'plugin.install',
        remove ? {repoPath, id: remove} : {repoPath, path})
      setPlugins(result)
      setPath('')
    } catch (e) { setError(errorMessage(e)) }
    finally { setPending(false) }
  }
  const [plugins, setPlugins] = useState<Plugin[]>()
  const [pending, setPending] = useState(false)
  const [error, setError] = useState('')
  const [reload, setReload] = useState(0)
  useEffect(() => {
    let current = true
    setError('')
    client.request<Plugin[]>('plugin.list', {repoPath}).then(value => { if (current) setPlugins(value) })
      .catch(e => { if (current) setError(errorMessage(e)) })
    return () => { current = false }
  }, [client, repoPath, reload])

  async function toggle(id: string, change: {enabled?: boolean; trusted?: boolean}) {
    setPending(true)
    setError('')
    try { setPlugins(await client.request<Plugin[]>('plugin.toggle', {repoPath, id, ...change})) }
    catch (e) { setError(errorMessage(e)) }
    finally { setPending(false) }
  }

  return <section className="lg-forge">
    <header className="lg-canvas-title"><h2>插件管理</h2><button disabled={pending} onClick={() => setReload(reload + 1)}>刷新列表</button></header>
    {error && <p role="alert" className="lg-warning">{error}</p>}
    <form onSubmit={e => {e.preventDefault(); void install()}}>
      <label>本地插件包<input required placeholder="ZIP 文件的绝对路径" value={path} onChange={e => setPath(e.target.value)}/></label>
      <button disabled={pending || !path}>安装插件</button>
    </form>
    {!plugins && !error && <p role="status" className="lg-note">正在读取插件清单…</p>}
    {plugins?.length === 0 && <p className="lg-note">当前仓库没有可用插件。</p>}
    {plugins?.map(plugin => <fieldset className="lg-plugin" disabled={pending} key={plugin.id}>
      <legend>{plugin.name}</legend><div className="lg-file-tools"><small>{sources[plugin.source]}</small><code>{plugin.id}</code></div>
      <dl className="lg-details"><dt>声明权限</dt><dd>{plugin.capabilities.map(capability => <code key={capability}>{capability} </code>)}</dd>
        {plugin.patterns.length > 0 && <><dt>文件匹配</dt><dd>{plugin.patterns.join('，')}</dd></>}</dl>
      {plugin.source === 'repository' && plugin.executable &&
        <label className="lg-check"><input type="checkbox" checked={plugin.trusted} onChange={e => void toggle(plugin.id, {trusted: e.target.checked})}/>信任此仓库的 WASM 插件</label>}
      <label className="lg-check"><input type="checkbox" checked={plugin.enabled} disabled={plugin.source === 'repository' && plugin.executable && !plugin.trusted}
        onChange={e => void toggle(plugin.id, {enabled: e.target.checked})}/>启用 {plugin.name}</label>
      {plugin.source === 'global' && plugin.id === 'loomgit.ai' && <>
        <button onClick={() => void install(plugin.id)}>卸载</button>
        {plugin.enabled && plugin.trusted && plugin.capabilities.includes('ai.assistant') &&
          <Assistant repoPath={repoPath} client={client} preview={preview} baskets={baskets}/>}
      </>}
    </fieldset>)}
  </section>
}
