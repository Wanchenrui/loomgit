const { contextBridge, ipcRenderer } = require('electron')

const invoke = (channel, ...args) => ipcRenderer.invoke(channel, ...args)

contextBridge.exposeInMainWorld('loomGit', {
  isDesktop: true,
  chooseDirectory: () => invoke('loomgit:choose-directory'),
  cloneRepository: (request) => invoke('loomgit:clone', request),
  openRepository: (repoPath) => invoke('loomgit:open', repoPath),
  listRecent: () => invoke('loomgit:recent'),
  updateCredential: (repoPath, request) => invoke('loomgit:credential', repoPath, request),
  refresh: (repoPath) => invoke('loomgit:refresh', repoPath),
  executePlan: (repoPath, title, steps, confirmations, expected) => invoke('loomgit:execute', repoPath, title, steps, confirmations, expected),
  rollback: (repoPath, recordId, expected) => invoke('loomgit:rollback', repoPath, recordId, expected),
  listRecovery: (repoPath) => invoke('loomgit:history', repoPath),
  inspectDiff: (repoPath, request) => invoke('loomgit:diff', repoPath, request),
  readReflog: (repoPath) => invoke('loomgit:reflog', repoPath),
  changeIndex: (repoPath, file, action, expected) => invoke('loomgit:index', repoPath, file, action, expected),
  diagnose: (text) => invoke('loomgit:diagnose', text),
  getUpdateState: () => invoke('loomgit:update-state'),
  checkForUpdates: () => invoke('loomgit:update-check'),
  downloadUpdate: () => invoke('loomgit:update-download'),
  installUpdate: () => invoke('loomgit:update-install'),
  onUpdateState: (callback) => {
    const listener = (_event, state) => callback(state)
    ipcRenderer.on('loomgit:update-state', listener)
    return () => ipcRenderer.removeListener('loomgit:update-state', listener)
  },
  onProgress: (callback) => {
    const listener = (_event, line) => callback(line)
    ipcRenderer.on('loomgit:progress', listener)
    return () => ipcRenderer.removeListener('loomgit:progress', listener)
  },
})
