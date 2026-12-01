const assert = require('node:assert/strict')
const { EventEmitter } = require('node:events')
const { test } = require('node:test')
const { createUpdates, releaseRepository } = require('../desktop/updates.cjs')
const { build } = require('../package.json')

function githubRelease(version) {
  const name = `LoomGit-${version}-Windows-x64-Portable.zip`
  return {
    tag_name: `v${version}`,
    assets: [{
      name,
      state: 'uploaded',
      browser_download_url: `https://github.com/${releaseRepository}/releases/download/v${version}/${name}`,
    }],
  }
}

test('portable checks are coalesced and expose the approved ZIP without running an installer', async () => {
  assert.equal(releaseRepository, `${build.publish.owner}/${build.publish.repo}`)
  const release = githubRelease('0.10.0')
  const opened = []
  let requests = 0
  const updates = createUpdates({
    currentVersion: '0.9.2',
    mode: 'portable',
    fetch: async () => {
      requests++
      return { ok: true, json: async () => release }
    },
    onChange() {},
    openExternal: async (url) => { opened.push(url) },
  })
  const [first, second] = await Promise.all([updates.check(), updates.check()])
  assert.equal(requests, 1)
  assert.equal(first.version, '0.10.0')
  assert.deepEqual(first, second)
  assert.equal(updates.install().status, 'available')
  await updates.download()
  assert.deepEqual(opened, [release.assets[0].browser_download_url])
})

test('portable checks allow no downgrade or prerelease and reject an asset from a different site', async () => {
  let release = githubRelease('0.1.0')
  const updates = createUpdates({
    currentVersion: '0.3.0',
    mode: 'portable',
    fetch: async () => ({ ok: true, json: async () => release }),
    onChange() {},
    openExternal: async () => { assert.fail('a download cannot be opened') },
  })
  assert.equal((await updates.check()).status, 'current')
  release = { ...githubRelease('0.4.0'), prerelease: true }
  assert.equal((await updates.check()).status, 'current')
  release = githubRelease('0.4.0')
  release.assets[0].browser_download_url = 'https://example.invalid/file.zip'
  assert.equal((await updates.check()).status, 'error')
  await updates.download()
})

test('an installed update waits for explicit download, completed Git work and explicit restart', async () => {
  const updater = new EventEmitter()
  let installing = false
  let downloading = false
  let gitBusy = true
  updater.checkForUpdates = async () => ({ isUpdateAvailable: true, updateInfo: { version: '0.4.0' } })
  updater.downloadUpdate = async () => {
    downloading = true
    updater.emit('download-progress', { percent: 55.5 })
  }
  updater.quitAndInstall = () => { installing = true }
  const states = []
  const updates = createUpdates({
    currentVersion: '0.3.0',
    mode: 'installed',
    updater,
    onChange: (state) => states.push(state),
    canInstall: () => !gitBusy,
  })
  assert.equal(updater.autoDownload, false)
  assert.equal(updater.autoInstallOnAppQuit, false)
  assert.equal((await updates.check()).status, 'available')
  assert.equal(downloading, false)
  assert.equal((await updates.download()).status, 'ready')
  assert.ok(states.some((state) => state.percent === 55))
  assert.equal((await updates.check()).status, 'ready')
  assert.equal(updates.install().status, 'ready')
  assert.equal(installing, false)
  gitBusy = false
  assert.equal(updates.install().status, 'installing')
  assert.equal(installing, true)
})
