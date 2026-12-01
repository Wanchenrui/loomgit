const releaseRepository = 'Wanchenrui/loomgit-releases'
const latestReleaseUrl = `https://api.github.com/repos/${releaseRepository}/releases/latest`

function portableUpdate(currentVersion, release) {
  const version = /^v(\d+\.\d+\.\d+)$/.exec(release.tag_name)?.[1]
  if (!version || release.draft || release.prerelease) return null
  const current = currentVersion.split('.').map(Number)
  const next = version.split('.').map(Number)
  const changed = next.findIndex((part, index) => part !== current[index])
  if (changed === -1 || next[changed] < current[changed]) return null

  const filename = `LoomGit-${version}-Windows-x64-Portable.zip`
  const url = `https://github.com/${releaseRepository}/releases/download/v${version}/${filename}`
  const asset = release.assets?.find((entry) => entry.name === filename && entry.state === 'uploaded' && entry.browser_download_url === url)
  if (!asset) throw new Error('新版的免安装包尚未就绪。')
  return { version, url }
}

function createUpdates({ currentVersion, mode, fetch, openExternal, updater, onChange, canInstall }) {
  let state = { currentVersion, mode, status: 'idle' }
  let checking
  let portable

  function set(status, details = {}) {
    state = { currentVersion, mode, status, ...details }
    onChange(state)
    return state
  }

  if (updater) {
    updater.autoDownload = false
    updater.autoInstallOnAppQuit = false
    updater.allowPrerelease = false
    updater.allowDowngrade = false
    updater.on('download-progress', (progress) => {
      if (state.status === 'downloading') set('downloading', {
        version: state.version,
        percent: Math.min(100, Math.max(0, Math.floor(progress.percent))),
      })
    })
    updater.on('error', () => {
      if (state.status === 'installing') set('ready', { version: state.version, message: '无法启动安装程序，请重试。' })
    })
  }

  async function check() {
    if (checking) return checking
    if (mode === 'development' || ['downloading', 'ready', 'installing'].includes(state.status)) return state
    checking = (async () => {
      set('checking')
      try {
        let version
        if (updater) {
          const result = await updater.checkForUpdates()
          if (result?.isUpdateAvailable) version = result.updateInfo.version
        } else {
          const response = await fetch(latestReleaseUrl, {
            headers: { Accept: 'application/vnd.github+json' },
            signal: AbortSignal.timeout(12_000),
          })
          if (!response.ok) throw new Error('无法读取版本信息。')
          portable = portableUpdate(currentVersion, await response.json())
          version = portable?.version
        }
        return version ? set('available', { version }) : set('current')
      } catch {
        return set('error', { message: '无法检查更新，请检查网络后重试。' })
      }
    })()
    try { return await checking } finally { checking = undefined }
  }

  async function download() {
    if (state.status !== 'available') return state
    const { version } = state
    set('downloading', { version })
    try {
      if (updater) {
        await updater.downloadUpdate()
        return set('ready', { version })
      }
      await openExternal(portable.url)
      return set('available', { version, message: '已在浏览器中打开下载。解压后运行新版。' })
    } catch {
      return set('available', { version, message: '未能下载更新，请重试。' })
    }
  }

  function install() {
    if (state.status !== 'ready') return state
    const { version } = state
    if (!canInstall()) return set('ready', { version, message: '请等当前 Git 操作完成后再重启。' })
    set('installing', { version })
    try { updater.quitAndInstall(true, true) } catch {
      return set('ready', { version, message: '无法启动安装程序，请重试。' })
    }
    return state
  }

  return { getState: () => state, check, download, install }
}

module.exports = { createUpdates, releaseRepository }
