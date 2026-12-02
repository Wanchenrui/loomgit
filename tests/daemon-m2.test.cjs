const assert = require('node:assert/strict')
const fs = require('node:fs/promises')
const os = require('node:os')
const path = require('node:path')
const { promisify } = require('node:util')
const { execFile } = require('node:child_process')
const exec = promisify(execFile)
const { execFileSync } = require('node:child_process')
const { test } = require('node:test')
const { setTimeout: delay } = require('node:timers/promises')
const { createSession } = require('./native-service.cjs')

async function fixture(t, options) {
  const tempRoot = await fs.realpath(os.tmpdir())
  const dir = await fs.mkdtemp(path.join(tempRoot, 'loomgit-m2-'))
  const repoPath = path.join(dir, 'work')
  await fs.mkdir(repoPath)
  const git = (...args) => execFileSync('git', ['-C', repoPath, ...args], { windowsHide: true, encoding: 'utf8' })
  git('init', '-q', '-b', 'main')
  git('config', 'user.name', 'M2 test')
  git('config', 'user.email', 'm2@example.invalid')
  git('commit', '--allow-empty', '-qm', 'initial')
  const session = createSession({ ...options, env: { ...process.env, LOOMGIT_STATE_DIR: path.join(dir, 'state') } })
  t.after(async () => {
    await session.close()
    await fs.rm(dir, { recursive: true, force: true, maxRetries: 8, retryDelay: 100 })
  })
  await session.rpc('repository.open', { repoPath })
  return { repoPath, dir, git, session }
}

test('10 concurrent stage requests keep FIFO submission order across repository aliases', async t => {
  const { repoPath, git, session } = await fixture(t)
  const alias = path.join(repoPath, 'sub')
  await fs.mkdir(alias)
  const names = Array.from({ length: 10 }, (_, i) => i + '.txt')
  await Promise.all(names.map(name => fs.writeFile(path.join(repoPath, name), name)))
  await session.rpc('repository.open', { repoPath: alias })
  const replies = await Promise.all(names.map((file, i) =>
    session.rpc('repository.changeIndex', { repoPath: i % 2 ? alias : repoPath, file, action: 'stage' })))
  for (const [i, snapshot] of replies.entries()) {
    assert.deepEqual(snapshot.files.filter(file => file.index === 'A').map(file => file.path), names.slice(0, i + 1))
  }
  assert.deepEqual(git('diff', '--cached', '--name-only').trim().split(/\r?\n/), names)
})

test('external file write and branch switch publish repository.changed within 250 ms', async t => {
  let accept
  const { repoPath } = await fixture(t, { onNotification(frame) { accept?.(frame) } })
  for (const [scope, filename, action] of [
    ['status', 'changed', () => fs.writeFile(path.join(repoPath, 'changed'), 'external')],
    ['head', '.git/HEAD', () => exec('git', ['-C', repoPath, 'switch', '-qc', 'new-branch'], { windowsHide: true })]
  ]) {
    await delay(150)
    let timer
    const event = new Promise(resolve => {
      accept = frame => {
        if (frame.method === 'repository.changed' && frame.params.scopes.includes(scope)) resolve({ frame, received: performance.timeOrigin + performance.now() })
      }
    })
    try {
      await action()
      const { frame, received } = await Promise.race([event, new Promise((_, reject) => {
        timer = setTimeout(() => reject(new Error('watch event timed out')), 2000)
      })])
      assert.equal(frame.params.repoPath, repoPath)
      const ms = received - (await fs.stat(path.join(repoPath, filename))).mtimeMs
      assert.ok(ms >= 0)
      t.diagnostic(scope + ' notification ' + ms.toFixed(2) + ' ms')
      assert.ok(ms < 250, 'notification took ' + ms + ' ms')
    } finally { clearTimeout(timer); accept = undefined }
  }
})

test('watcher ignores transaction metadata and lock files', async t => {
  const events = []
  const { repoPath } = await fixture(t, { onNotification: frame => events.push(frame) })
  await delay(160)
  events.length = 0
  const internal = path.join(repoPath, '.git', 'loomgit')
  await fs.mkdir(internal, { recursive: true })
  await fs.writeFile(path.join(internal, 'private.json'), '{}')
  await fs.writeFile(path.join(repoPath, 'editor.lock'), 'locked')
  await delay(200)
  assert.equal(events.filter(e => e.method === 'repository.changed').length, 0)
})

test('offline clone registers a canonical recent repository and removal persists', async t => {
  const { repoPath, dir, session } = await fixture(t)
  const destination = path.join(dir, 'clone')
  const clone = await session.rpc('repository.clone', { url: repoPath, destination })
  assert.equal(clone.path, destination)
  assert.deepEqual(await session.rpc('recent.list', {}), [destination, repoPath])
  assert.deepEqual(await session.rpc('recent.remove', { repoPath: destination }), [repoPath])
  assert.deepEqual(await session.rpc('recent.list', {}), [repoPath])
})

test('Git HTTP credential challenge travels through auth.prompt and the actual askpass executable', async t => {
  const http = require('node:http')
  const { once } = require('node:events')
  const prompts = []
  let authenticated = false
  let closeOnPrompt = false
  let closed
  const server = http.createServer((req, res) => {
    if (req.headers.authorization === 'Basic ' + Buffer.from('fixture:interactive-value').toString('base64')) {
      authenticated = true
      res.writeHead(404)
    } else { res.writeHead(401, { 'WWW-Authenticate': 'Basic realm="LoomGit fixture"' }) }
    res.end()
  })
  server.listen(0, '127.0.0.1')
  await once(server, 'listening')
  t.after(() => server.close())
  const dir = await fs.mkdtemp(path.join(os.tmpdir(), 'loomgit-askpass-'))
  const remote = 'https://loomgit-askpass.invalid/'
  const url = 'http://127.0.0.1:' + server.address().port + '/'
  const session = createSession({
    env: { ...process.env, LOOMGIT_STATE_DIR: path.join(dir, 'state'),
      GIT_CONFIG_COUNT: '2', GIT_CONFIG_KEY_0: 'url.' + url + '.insteadOf', GIT_CONFIG_VALUE_0: remote,
      GIT_CONFIG_KEY_1: 'credential.helper', GIT_CONFIG_VALUE_1: '', NO_PROXY: '127.0.0.1' },
    onNotification(frame) {
      if (frame.method !== 'auth.prompt') return
      const { requestId, prompt } = frame.params
      prompts.push(prompt)
      if (closeOnPrompt) { closed = session.close(); return }
      session.rpc('auth.reply', { requestId, value: /username/i.test(prompt) ? 'fixture' : 'interactive-value' })
    }
  })
  t.after(async () => { await session.close(); await fs.rm(dir, { recursive: true, force: true, maxRetries: 8 }) })
  await assert.rejects(session.rpc('repository.clone', { url: remote + 'demo.git', destination: path.join(dir, 'demo') }),
    error => !error.message.includes('interactive-value'))
  assert.equal(authenticated, true)
  assert.equal(prompts.length, 2)
  closeOnPrompt = true
  const start = performance.now()
  await assert.rejects(session.rpc('repository.clone', { url: remote + 'demo.git', destination: path.join(dir, 'cancelled') }))
  await closed
  assert.ok(performance.now() - start < 10_000, 'closed input should cancel the credential prompt')
})
