import { useRef } from 'react'
import { Check, Download, ImagePlus, RefreshCw } from 'lucide-react'
import { DialogContent, DialogHeader, DialogTitle } from '@/components/ui/dialog'
import type { useAppearance } from '@/hooks/use-appearance'
import type { useUpdates } from '@/hooks/use-updates'
import type { UpdateState } from '@/types/updates'
import { imageAccept, palettes } from '@/lib/appearance'
import './settings.css'

interface SettingsPanelProps {
  appearance: ReturnType<typeof useAppearance>
  updates: ReturnType<typeof useUpdates>
  gitBusy: boolean
}

function updateStatus(update: UpdateState | null, gitBusy: boolean) {
  if (!update) return ''
  if (update.message) return update.message
  switch (update.status) {
    case 'checking': return '正在检查更新…'
    case 'current': return '已是最新版本'
    case 'available': return `发现新版本 ${update.version}`
    case 'downloading': return update.percent === undefined ? '正在下载…' : `正在下载 ${update.percent}%`
    case 'ready': return gitBusy ? '等待当前 Git 操作完成' : `版本 ${update.version} 已下载`
    case 'installing': return '正在重启并安装…'
    default: return ''
  }
}

export function SettingsPanel({ appearance, updates, gitBusy }: SettingsPanelProps) {
  const fileInput = useRef<HTMLInputElement>(null)
  const { skin, imageUrl, loading, saving, error } = appearance
  const { update, updateError } = updates
  const busy = loading || saving

  return (
    <DialogContent className="settings-panel" aria-describedby={undefined}>
      <DialogHeader><DialogTitle>设置</DialogTitle></DialogHeader>
      <fieldset className="settings-skins" disabled={busy}>
        <legend>皮肤</legend>
        <div className="skin-options">
          {palettes.map(({ id, label }) => (
            <label key={id} className="skin-option">
              <input type="radio" name="loomgit-skin" checked={skin === id} onChange={() => appearance.select(id)} className="sr-only" />
              <span className="skin-preview" data-palette={id} aria-hidden="true"><i /><span><i /><i /></span></span>
              <span className="skin-label">{label}{skin === id && <Check aria-hidden="true" />}</span>
            </label>
          ))}
        </div>
      </fieldset>

      <div className="settings-image">
        {imageUrl && <img src={imageUrl} alt="" />}
        <div>
          <h3>自定义图片</h3>
          <p>{skin === 'custom' ? '当前背景' : 'JPG、PNG、WebP · 最大 20 MB'}</p>
        </div>
        <input ref={fileInput} type="file" accept={imageAccept} hidden onChange={(event) => {
          const file = event.currentTarget.files?.[0]
          event.currentTarget.value = ''
          if (file) void appearance.upload(file)
        }} />
        <div className="settings-actions">
          {imageUrl && skin !== 'custom' && <button type="button" className="secondary-button" disabled={busy} onClick={() => appearance.select('custom')}>使用图片</button>}
          <button type="button" className="secondary-button" disabled={busy} onClick={() => fileInput.current?.click()}>
            <ImagePlus />{imageUrl ? '更换图片' : '选择图片'}
          </button>
          {imageUrl && <button type="button" className="settings-text-button" disabled={busy} onClick={() => void appearance.remove()}>移除</button>}
        </div>
      </div>
      {saving && <p className="settings-feedback" role="status">正在保存皮肤…</p>}
      {error && <p className="form-error" role="alert">{error}</p>}

      {(update || updateError) && (
        <section className="settings-update" aria-labelledby="updates-heading">
          <div>
            <h3 id="updates-heading">软件更新</h3>
            {update && <p>当前版本 {update.currentVersion}{update.mode === 'portable' ? ' · 免安装版' : ''}</p>}
          </div>
          {update && update.mode !== 'development' && <div className="settings-actions">
            {update.status === 'available' && (
              <button type="button" className="primary-button" onClick={() => void updates.download()}>
                <Download />{update.mode === 'portable' ? '下载新版 ZIP' : '下载更新'}
              </button>
            )}
            {update.status === 'ready' && (
              <button type="button" className="primary-button" disabled={gitBusy} onClick={() => void updates.install()}>
                <RefreshCw />重启并安装
              </button>
            )}
            {['idle', 'checking', 'current', 'error'].includes(update.status) && (
              <button type="button" className="secondary-button" disabled={update.status === 'checking'} onClick={() => void updates.check()}>
                <RefreshCw />检查更新
              </button>
            )}
          </div>}
          <div className="settings-update-status" role="status">
            {updateError || updateStatus(update, gitBusy)}
          </div>
        </section>
      )}
    </DialogContent>
  )
}
