import {useState, type FormEvent} from 'react'
import {errorMessage, type Basket, type DraftStep, type WorkbenchClient} from './types'

interface Reply {
  text?: string
  steps?: DraftStep[]
  hostRequest?: Record<string, unknown>
}

export function Assistant({client, repoPath, baskets, preview}: {
  client: WorkbenchClient; repoPath: string; baskets: Basket[]; preview: (steps: DraftStep[]) => void
}) {
  const [provider, setProvider] = useState('ollama')
  const [task, setTask] = useState('commit')
  const [pending, setPending] = useState(false)
  const [message, setMessage] = useState('')
  const [answer, setAnswer] = useState('')
  const [basket, setBasket] = useState('')
  async function submit(event: FormEvent<HTMLFormElement>, configure = false) {
    event.preventDefault()
    const form = event.currentTarget
    const params = {repoPath, ...Object.fromEntries(new FormData(form))}
    setPending(true)
    setMessage('')
    setAnswer('')
    try {
      if (configure) {
        await client.request('plugin.configureEndpoint', params)
        setMessage('配置已保存')
        return
      }
      let result = await client.request<Reply>('plugin.assist', params)
      if (result.hostRequest) {
        if (!client.languageModel) throw new Error('请在 VS Code 中使用宿主模型。')
        const reply = await client.request<{text: string}>('host.lmComplete', result.hostRequest)
        result = await client.request<Reply>('plugin.assist', {...params, completion: reply.text})
      }
      if (result.steps) preview(result.steps)
      else setAnswer(result.text || '')
    } catch (e) { setMessage(errorMessage(e)) }
    finally {
      const token = form.elements.namedItem('token')
      if (token instanceof HTMLInputElement) token.value = ''
      setPending(false)
    }
  }
  return <fieldset className="lg-forge-actions" disabled={pending}>
    <details><summary>配置模型</summary>
      <form onSubmit={e => void submit(e, true)}>
        <label>模型服务<select name="provider" value={provider} onChange={e => setProvider(e.target.value)}>
          <option value="ollama">本地 Ollama</option>
          <option value="openai">企业 OpenAI 兼容服务</option>
          {client.languageModel && <option value="vscode">VS Code 宿主模型</option>}
        </select></label>
        {provider !== 'vscode' && <label>服务地址<input key={provider} name="url" type="url" required
          defaultValue={provider === 'ollama' ? 'http://127.0.0.1:11434' : ''} placeholder="https://host:port"/></label>}
        <label>模型名称<input name="model" required/></label>
        {provider === 'openai' && <label>访问令牌<input type="password" autoComplete="off" name="token"/></label>}
        <button>保存配置</button>
      </form>
    </details>
    <form onSubmit={e => void submit(e)}>
      <label>辅助任务<select name="task" value={task} onChange={e => {setTask(e.target.value); setAnswer('')}}>
        <option value="commit">起草提交说明</option><option value="baskets">建议拆分篮子</option>
        <option value="conflict">解释冲突</option><option value="plan">起草操作组合</option>
      </select></label>
      {task === 'commit' && <label>改动范围<select name="basketId" value={basket} onChange={e => {setBasket(e.target.value); setAnswer('')}}>
        <option value="">暂存区</option>
        {baskets.filter(b => !b.locked).map(b => <option key={b.id} value={b.id}>{b.name}</option>)}
      </select></label>}
      {task === 'conflict' && <label>冲突文件<input name="path" required placeholder="仓库相对路径"/></label>}
      <label>要求<textarea name="prompt" required={task === 'plan'} maxLength={8192}/></label>
      <button>{pending ? '正在处理…' : '发送请求'}</button>
    </form>
    {message && <p role="status">{message}</p>}
    {answer && <><pre className="lg-raw">{answer}</pre>
      {task === 'commit' && <button onClick={() => preview([{operation: 'commit', params: {message: answer, stagedOnly: !basket, basketId: basket}}])}>预览提交</button>}
    </>}
  </fieldset>
}
