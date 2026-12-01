import { useState, type FormEvent } from 'react'
import { Cloud, FolderOpen, KeyRound, Laptop, LockKeyhole, ShieldCheck } from 'lucide-react'
import { Dialog, DialogContent, DialogDescription, DialogHeader, DialogTitle } from '@/components/ui/dialog'
import type { CloneRequest, CredentialRequest, RecentRepository, RepoSnapshot } from '@/types/git'

interface ConnectDialogProps {
  open: boolean
  onOpenChange: (open: boolean) => void
  onClone: (request: CloneRequest) => Promise<string>
  onOpenRepository: (path: string) => Promise<string>
  onUpdateCredential: (request: CredentialRequest) => Promise<string>
  remotes: RepoSnapshot['remotes']
  recent: RecentRepository[]
  onExplore: () => void
}

export function ConnectDialog({ open, onOpenChange, onClone, onOpenRepository, onUpdateCredential, remotes, recent, onExplore }: ConnectDialogProps) {
  const isDesktop = Boolean(window.loomGit)
  const [tab, setTab] = useState<'clone' | 'open' | 'credential'>('open')
  const [url, setUrl] = useState('')
  const [destination, setDestination] = useState('')
  const [localPath, setLocalPath] = useState('')
  const [username, setUsername] = useState('')
  const [token, setToken] = useState('')
  const [saveToken, setSaveToken] = useState(false)
  const [remote, setRemote] = useState('')
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState('')
  const httpsRemotes = remotes.filter(({ url }) => /^https:\/\//i.test(url))
  const mode = tab === 'credential' && !httpsRemotes.length ? 'open' : tab
  const selectedRemote = httpsRemotes.some((entry) => entry.name === remote) ? remote : httpsRemotes[0]?.name || ''
  const httpsClone = /^https:\/\//i.test(url.trim())

  function selectTab(next: typeof tab) {
    setTab(next)
    setError('')
    setToken('')
    setUsername('')
    setSaveToken(false)
  }

  const chooseDirectory = async (target: 'clone' | 'open') => {
    try {
      const directory = await window.loomGit?.chooseDirectory()
      if (typeof directory !== 'string') return
      if (target === 'clone') setDestination(directory)
      else setLocalPath(directory)
    } catch (error) { setError(String(error)) }
  }

  const connect = async (action: () => Promise<string>, closeOnSuccess = false) => {
    if (busy) return
    setBusy(true)
    setError('')
    try {
      const message = await action()
      setError(message)
      if (!message) {
        setToken('')
        if (closeOnSuccess) onOpenChange(false)
      }
    } catch (error) { setError(String(error)) }
    finally { setBusy(false) }
  }

  const submit = (event: FormEvent) => {
    event.preventDefault()
    if (mode === 'clone' && (!url.trim() || !destination.trim())) {
      setError('请填写远程仓库地址和目标目录。')
      return
    }
    if (mode === 'open' && !localPath.trim()) {
      setError('请选择要打开的本地仓库。')
      return
    }
    if (mode === 'credential') {
      if (!token.trim()) { setError('请输入新的访问令牌。'); return }
      void connect(() => onUpdateCredential({ remote: selectedRemote, username: username.trim(), token, saveToken }), true)
    } else if (mode === 'clone') void connect(() => onClone({
      url: url.trim(), destination: destination.trim(),
      ...(httpsClone ? { username: username.trim(), token, saveToken } : {}),
    }))
    else void connect(() => onOpenRepository(localPath.trim()))
  }

  return (
    <Dialog open={open} onOpenChange={(next) => {
      if (busy) return
      if (!next) { setError(''); setToken('') }
      onOpenChange(next)
    }}>
      <DialogContent className="connect-dialog" showCloseButton={!busy}>
        <DialogHeader>
          <div className="dialog-operation-label"><Cloud /> 授权仓库连接</div>
          <DialogTitle>{isDesktop ? '连接你的 Git 工作区' : '真实仓库在 Windows 桌面端连接'}</DialogTitle>
          <DialogDescription>
            {isDesktop ? '支持 HTTPS 个人访问令牌或现有 SSH 授权。凭据不会写进仓库地址。' : '当前为交互预览，使用内置演示数据，不会请求或上传你的仓库凭据。'}
          </DialogDescription>
        </DialogHeader>
        {!isDesktop ? (
          <div className="browser-connect-note">
            <Laptop />
            <div>
              <strong>桌面端提供真实 Git 能力</strong>
              <p>克隆授权仓库、读取提交图、执行白名单组合与本地回滚均在 Windows 客户端内完成。</p>
              <span><ShieldCheck /> 令牌可通过 Windows 系统安全存储加密保存</span>
            </div>
            <button type="button" className="primary-button full-button" onClick={() => { onExplore(); onOpenChange(false) }}>继续探索操作组合</button>
          </div>
        ) : (
          <form onSubmit={submit} className="connect-form">
            <div className="segmented-control" aria-label="连接方式">
              <button type="button" aria-pressed={mode === 'open'} className={mode === 'open' ? 'active' : ''} disabled={busy} onClick={() => selectTab('open')}><FolderOpen />打开本地仓库</button>
              <button type="button" aria-pressed={mode === 'clone'} className={mode === 'clone' ? 'active' : ''} disabled={busy} onClick={() => selectTab('clone')}><Cloud />克隆远程仓库</button>
              {httpsRemotes.length > 0 && <button type="button" aria-pressed={mode === 'credential'} className={mode === 'credential' ? 'active' : ''} disabled={busy} onClick={() => selectTab('credential')}><KeyRound />更新令牌</button>}
            </div>
            <fieldset className="connection-fields" disabled={busy}>
            {mode === 'clone' && (
              <>
                <label className="field-label">远程仓库地址
                  <input value={url} onChange={(event) => setUrl(event.target.value)} placeholder="https://github.com/org/repository.git" autoComplete="url" />
                  <span>支持 HTTPS 与 SSH。HTTPS 令牌可在下方单独填写。</span>
                </label>
                <label className="field-label">目标目录
                  <span className="path-input"><input value={destination} onChange={(event) => setDestination(event.target.value)} placeholder="选择空目录" /><button type="button" onClick={() => chooseDirectory('clone')}>浏览</button></span>
                </label>
              </>
            )}
            {mode === 'open' && (
              <label className="field-label">本地仓库目录
                <span className="path-input"><input value={localPath} onChange={(event) => setLocalPath(event.target.value)} placeholder="包含 .git 的工作目录" /><button type="button" onClick={() => chooseDirectory('open')}>浏览</button></span>
                <span>可选择仓库根目录或其中的子目录。</span>
              </label>
            )}
            {mode === 'credential' && <label className="field-label">远程
              <select aria-label="远程" value={selectedRemote} onChange={(event) => setRemote(event.target.value)}>
                {httpsRemotes.map((entry) => <option key={entry.name} value={entry.name}>{entry.name} · {entry.url}</option>)}
              </select>
            </label>}
            {(mode === 'credential' || mode === 'clone' && httpsClone) && <>
              <div className="credential-grid">
                <label className="field-label">用户名（可选）
                  <input value={username} onChange={(event) => setUsername(event.target.value)} maxLength={160} placeholder="Git 用户名" autoComplete="username" />
                </label>
                <label className="field-label">{mode === 'credential' ? '新访问令牌' : '访问令牌（可选）'}
                  <span className="icon-input"><KeyRound /><input type="password" value={token} onChange={(event) => setToken(event.target.value)} maxLength={4096} placeholder="PAT / 访问令牌" autoComplete="new-password" /></span>
                </label>
              </div>
              <label className="check-label"><input type="checkbox" checked={saveToken} onChange={(event) => setSaveToken(event.target.checked)} /><span><LockKeyhole />使用系统安全存储加密保存令牌</span></label>
            </>}
            </fieldset>
            {error && <p className="form-error" role="alert">{error}</p>}
            <button type="submit" className="primary-button full-button" disabled={busy}>{busy ? '正在处理…' : mode === 'clone' ? '开始克隆' : mode === 'open' ? '打开仓库' : '更新令牌'}</button>
            {mode === 'open' && recent.length > 0 && <div className="recent-list"><h2>最近打开</h2>{recent.map((entry) => (
              <button type="button" key={entry.path} disabled={busy} onClick={() => void connect(() => onOpenRepository(entry.path))}>
                <FolderOpen /><span><strong>{entry.name}</strong><small>{entry.path}</small></span>
              </button>
            ))}</div>}
          </form>
        )}
      </DialogContent>
    </Dialog>
  )
}
