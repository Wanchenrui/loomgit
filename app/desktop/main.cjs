const { app, BrowserWindow, dialog, ipcMain, net, protocol, safeStorage, session, shell } = require('electron')
const { existsSync } = require('node:fs')
const path = require('node:path')
const { pathToFileURL } = require('node:url')
const { createGitService, validateRemoteUrl } = require('./git-service.cjs')
const { diagnoseGitError, sanitizeText } = require('../shared/diagnostics.mjs')
const { jsonStore, recoveryStore, keyFor } = require('./storage.cjs')
const { createUpdates } = require('./updates.cjs')

let mainWindow = null
const useDevServer = !app.isPackaged && process.argv.includes('--loomgit-dev')
const appOrigin = useDevServer ? 'http://127.0.0.1:3000' : 'app://bundle'
const repositories = new Map()
const sessionCredentials = new Map()
const storedCredentials = jsonStore(() => path.join(app.getPath('userData'), 'secure-credentials-v1.json'))
const recentRepositories = jsonStore(() => path.join(app.getPath('userData'), 'recent-repositories-v1.json'))
const history = recoveryStore(() => path.join(app.getPath('userData'), 'recovery-history-v1.json'))
let activeMutations = 0
let updates

function initUpdates() {
  const packaged = app.isPackaged && process.platform === 'win32'
  const installed = packaged && existsSync(path.join(process.resourcesPath, 'loomgit.installed'))
  updates = createUpdates({
    currentVersion: app.getVersion(),
    mode: installed ? 'installed' : packaged ? 'portable' : 'development',
    updater: installed ? require('electron-updater').autoUpdater : undefined,
    fetch: (url, options) => net.fetch(url, options),
    openExternal: (url) => shell.openExternal(url),
    canInstall: () => activeMutations === 0,
    onChange: (state) => {
      if (mainWindow && !mainWindow.isDestroyed()) mainWindow.webContents.send('loomgit:update-state', state)
    },
  })
}

async function canStoreCredentials() {
  return (process.platform !== 'linux' || safeStorage.getSelectedStorageBackend() !== 'basic_text') &&
    await safeStorage.isAsyncEncryptionAvailable()
}

async function setCredential(url, auth, save) {
  if (typeof auth.token !== 'string' || !auth.token.trim()) return ''
  const entry = { token: auth.token, username: auth.username || 'oauth2' }
  sessionCredentials.set(url, entry)
  if (!save) return ''
  try {
    if (!await canStoreCredentials()) return '系统安全存储不可用，令牌保留在当前会话。'
    const secret = (await safeStorage.encryptStringAsync(entry.token)).toString('base64')
    await storedCredentials.update((data) => { data[keyFor(url)] = { url, username: entry.username, secret } })
    return ''
  } catch { return '写入加密凭据失败，令牌保留在当前会话。' }
}

async function lookupAuth(_repoPath, url) {
  if (sessionCredentials.has(url)) return sessionCredentials.get(url)
  if (!await canStoreCredentials().catch(() => false)) return undefined
  const item = (await storedCredentials.read().catch(() => ({})))[keyFor(url)]
  if (!item) return undefined
  try {
    const encrypted = Buffer.from(item.secret, 'base64')
    let token
    try { token = (await safeStorage.decryptStringAsync(encrypted)).result }
    catch { token = safeStorage.decryptString(encrypted) }
    const auth = { username: item.username, token }
    sessionCredentials.set(url, auth)
    return auth
  } catch { return undefined }
}

const service = createGitService({
  onProgress: (line) => {
    if (mainWindow && !mainWindow.isDestroyed()) mainWindow.webContents.send('loomgit:progress', sanitizeText(line))
  },
  onRecord: (record) => history.put(record, repositories.get(record.repoPath)?.alias),
  lookupAuth,
})

protocol.registerSchemesAsPrivileged([{ scheme: 'app', privileges: { standard: true, secure: true, supportFetchAPI: true } }])
app.enableSandbox()

function allowedUrl(value) {
  try {
    const url = new URL(value)
    return useDevServer ? url.origin === appOrigin : url.protocol === 'app:' && url.host === 'bundle'
  } catch { return false }
}

function validateSender(event) {
  return Boolean(mainWindow && event.sender === mainWindow.webContents && event.senderFrame && event.senderFrame === event.sender.mainFrame &&
    allowedUrl(event.senderFrame.url))
}

function guarded(channel, handler, mutating = false) {
  ipcMain.handle(channel, async (event, ...args) => {
    if (!validateSender(event)) throw new Error('调用来源无效。')
    if (mutating && updates.getState().status === 'installing') throw new Error('正在重启安装更新。')
    if (mutating) activeMutations += 1
    try { return await handler(...args) } catch (error) {
      const diagnosis = diagnoseGitError(error?.message || error)
      return { ok: false, message: diagnosis.title, diagnosis }
    } finally { if (mutating) activeMutations -= 1 }
  })
}

function knownRepository(repoPath) {
  const repo = repositories.get(repoPath)
  if (!repo) throw new Error('请先连接这个仓库。')
  return repo
}

async function remember(result, alias) {
  if (!result.ok || !result.snapshot) return result
  const { name, path: repoPath } = result.snapshot
  repositories.set(repoPath, { alias: path.resolve(alias) })
  try {
    await recentRepositories.update((data) => {
      const entries = Array.isArray(data.repositories) ? data.repositories : []
      data.repositories = [{ name, path: repoPath }, ...entries.filter((entry) => entry.path !== repoPath)].slice(0, 8)
    })
  } catch { result.warning = '最近打开的仓库列表写入失败。' }
  return result
}

function registerIpc() {
  for (const [channel, action] of [
    ['state', updates.getState], ['check', updates.check], ['download', updates.download], ['install', updates.install],
  ]) {
    ipcMain.handle(`loomgit:update-${channel}`, (event) => {
      if (!validateSender(event)) throw new Error('调用来源无效。')
      return action()
    })
  }
  guarded('loomgit:choose-directory', async () => {
    const result = await dialog.showOpenDialog(mainWindow, { properties: ['openDirectory', 'createDirectory'], title: '选择 Git 仓库目录' })
    return result.canceled ? null : result.filePaths[0]
  })
  guarded('loomgit:recent', async () => (await recentRepositories.read()).repositories ?? [])
  guarded('loomgit:credential', async (repoPath, request) => {
    knownRepository(repoPath)
    if (typeof request?.remote !== 'string' || !request.remote || request.remote.startsWith('-') ||
      typeof request?.token !== 'string' || !request.token.trim() || request.token.length > 4096 ||
      typeof request.username !== 'string' || request.username.length > 160) throw new Error('请选择远程并填写有效的访问令牌。')
    const url = await service.credentialUrl(repoPath, request.remote)
    const warning = await setCredential(url, request, request.saveToken)
    return { ok: true, message: request.saveToken && !warning ? 'HTTPS 令牌已加密保存。' : 'HTTPS 令牌已更新。', warning }
  }, true)
  guarded('loomgit:clone', async (request) => {
    const result = await service.cloneRepository(request)
    if (!result.ok) return result
    await remember(result, request.destination)
    const url = validateRemoteUrl(request.url)
    const warning = /^https:\/\//i.test(url) ? await setCredential(url, request, request.saveToken) : ''
    if (warning) result.warning = [result.warning, warning].filter(Boolean).join(' ')
    return result
  }, true)
  guarded('loomgit:open', async (repoPath) => remember(await service.openRepository(repoPath), repoPath))
  guarded('loomgit:refresh', async (repoPath) => {
    knownRepository(repoPath)
    return service.openRepository(repoPath)
  })
  guarded('loomgit:execute', async (repoPath, title, steps, confirmations, expected) => {
    knownRepository(repoPath)
    return service.executePlan(repoPath, title, steps, confirmations, expected)
  }, true)
  guarded('loomgit:rollback', async (repoPath, recordId, expected) => {
    const repo = knownRepository(repoPath)
    const records = await history.list(repoPath, repo.alias)
    return service.rollback(repoPath, records.find((item) => item.id === recordId), expected)
  }, true)
  guarded('loomgit:history', async (repoPath) => history.list(repoPath, knownRepository(repoPath).alias))
  guarded('loomgit:diff', async (repoPath, request) => {
    knownRepository(repoPath)
    return service.inspectDiff(repoPath, request)
  })
  guarded('loomgit:reflog', async (repoPath) => {
    knownRepository(repoPath)
    return service.readReflog(repoPath)
  })
  guarded('loomgit:index', async (repoPath, file, action, expected) => {
    knownRepository(repoPath)
    return service.changeIndex(repoPath, file, action, expected)
  }, true)
  guarded('loomgit:diagnose', async (text) => diagnoseGitError(text))
}

function registerProtocol() {
  const dist = path.resolve(__dirname, '..', 'dist')
  protocol.handle('app', (request) => {
    const url = new URL(request.url)
    if (url.host !== 'bundle') return new Response('Not found', { status: 404 })
    const pathname = url.pathname === '/' ? '/index.html' : decodeURIComponent(url.pathname)
    const target = path.resolve(dist, `.${pathname}`)
    if (!target.startsWith(`${dist}${path.sep}`)) return new Response('Forbidden', { status: 403 })
    return net.fetch(pathToFileURL(target).toString())
  })
  session.defaultSession.setPermissionRequestHandler((_contents, _permission, callback) => callback(false))
  session.defaultSession.setPermissionCheckHandler(() => false)
  session.defaultSession.webRequest.onHeadersReceived({ urls: ['app://bundle/*'] }, (details, callback) => {
    const headers = { ...details.responseHeaders }
    headers['Content-Security-Policy'] = ["default-src 'self'; script-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data: blob:; connect-src 'self'; worker-src 'self' blob:; font-src 'self' data:"]
    callback({ responseHeaders: headers })
  })
}

async function createWindow() {
  const window = new BrowserWindow({
    width: 1500, height: 960, minWidth: 360, minHeight: 640, show: false,
    backgroundColor: '#050100', title: 'LoomGit 织仓',
    webPreferences: {
      preload: path.join(__dirname, 'preload.cjs'), nodeIntegration: false, contextIsolation: true,
      sandbox: true, webSecurity: true, allowRunningInsecureContent: false, webviewTag: false,
    },
  })
  mainWindow = window
  window.setMenuBarVisibility(false)
  window.once('ready-to-show', () => window.show())
  window.on('close', (event) => {
    if (!activeMutations) return
    event.preventDefault()
    dialog.showMessageBoxSync(window, { type: 'info', message: 'Git 操作正在执行。', detail: '请等操作结束并写入恢复记录后，再关闭窗口。' })
  })
  window.on('closed', () => { if (mainWindow === window) mainWindow = null })
  window.webContents.setWindowOpenHandler(({ url }) => {
    if (/^https:\/\/[a-z0-9.-]+\//i.test(url)) void shell.openExternal(url).catch(console.error)
    return { action: 'deny' }
  })
  for (const eventName of ['will-navigate', 'will-redirect']) {
    window.webContents.on(eventName, (event, url) => { if (!allowedUrl(event.url || url)) event.preventDefault() })
  }
  await window.loadURL(useDevServer ? appOrigin : `${appOrigin}/index.html`)
}

if (!app.requestSingleInstanceLock()) app.quit()
else {
  app.on('second-instance', () => {
    if (!mainWindow) return
    if (mainWindow.isMinimized()) mainWindow.restore()
    mainWindow.focus()
  })
  app.whenReady().then(async () => {
    registerProtocol()
    initUpdates()
    registerIpc()
    await createWindow()
    if (updates.getState().mode !== 'development') {
      setTimeout(() => void updates.check(), 1500).unref()
      setInterval(() => void updates.check(), 4 * 60 * 60 * 1000).unref()
    }
    app.on('activate', () => {
      if (!mainWindow) void createWindow().catch(console.error)
    })
  }).catch((error) => {
    dialog.showErrorBox('LoomGit 启动失败', sanitizeText(error.message))
    app.quit()
  })
  app.on('window-all-closed', () => { if (process.platform !== 'darwin') app.quit() })
}
