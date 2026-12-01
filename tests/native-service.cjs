const { spawn } = require('node:child_process')
const { createInterface } = require('node:readline')
const path = require('node:path')
const fs = require('node:fs')
const os = require('node:os')
const { once } = require('node:events')

function createSession({ env = process.env, onNotification = () => {} } = {}) {
  let child
  let privateState
  let stopped
  let closing = false
  let serial = 0
  const pending = new Map()
  const opened = new Map()
  const target = process.env.CARGO_TARGET_DIR || path.resolve(__dirname, '../target')
  const executable = process.env.LOOMGIT_DAEMON || path.join(target, 'debug', process.platform === 'win32' ? 'loomgit-daemon.exe' : 'loomgit-daemon')

  function start() {
    if (!env.LOOMGIT_STATE_DIR) privateState = fs.mkdtempSync(path.join(os.tmpdir(), 'loomgit-client-state-'))
    child = spawn(executable, [], { stdio: ['pipe', 'pipe', 'inherit'], windowsHide: true,
      env: privateState ? { ...env, LOOMGIT_STATE_DIR: privateState } : env })
    createInterface({ input: child.stdout }).on('line', line => {
      const reply = JSON.parse(line)
      if (reply.method && reply.id === undefined) { onNotification(reply); return }
      const wait = pending.get(reply.id)
      if (!wait) return
      pending.delete(reply.id)
      if (reply.error) wait.reject(new Error(reply.error.message))
      else wait.resolve(reply.result)
    })
    function fail(error) {
      stopped = error
      for (const wait of pending.values()) wait.reject(error)
      pending.clear()
      opened.clear()
    }
    child.on('error', fail)
    // stdout may still contain the response when the process exits.
    child.on('close', (code, signal) => {
      const methods = [...pending.values()].map(wait => wait.method).join(', ')
      fail(new Error('loomgit-daemon ' + child.pid + ' closed, code=' + code + ', signal=' + signal +
        ', shutdown requested=' + closing + ', pending=' + methods))
    })
    child.stdin.on('error', fail)
  }

  function rpc(method, params) {
    if (stopped) return Promise.reject(stopped)
    if (!child) start()
    const id = ++serial
    return new Promise((resolve, reject) => {
      pending.set(id, { method, resolve, reject })
      child.stdin.write(JSON.stringify({ jsonrpc: '2.0', id, method, params }) + '\n', error => {
        if (error && pending.delete(id)) reject(error)
      })
    })
  }

  async function close() {
    if (child && child.exitCode === null && child.pid) {
      closing = true
      const closed = once(child, 'close')
      child.stdin.end()
      await closed
    }
    if (privateState) await fs.promises.rm(privateState, { recursive: true, force: true, maxRetries: 8 })
  }

  async function open(repoPath) {
    if (!opened.has(repoPath)) opened.set(repoPath, rpc('repository.open', { repoPath }))
    try { return await opened.get(repoPath) }
    catch (error) { opened.delete(repoPath); throw error }
  }

  async function call(repoPath, method, params = {}) {
    await open(repoPath)
    return rpc(method, { repoPath, ...params })
  }

  function createGitService({ onRecord } = {}) {
    async function wrap(work) {
      try { return { ok: true, ...await work() } }
      catch (error) { return { ok: false, message: error.message, diagnosis: { evidence: error.message } } }
    }
    async function mutation(repoPath, method, params) {
      const result = await call(repoPath, method, params)
      if (result.recovery && onRecord) await onRecord(result.recovery)
      return result
    }
    return {
      getSnapshot: repoPath => call(repoPath, 'repository.snapshot'),
      openRepository: repoPath => wrap(async () => ({ snapshot: await rpc('repository.open', { repoPath }) })),
      inspectDiff: (repoPath, request) => wrap(() => call(repoPath, 'repository.diff', { request })),
      readReflog: repoPath => wrap(async () => ({ entries: await call(repoPath, 'repository.reflog') })),
      changeIndex: (repoPath, file, action, expected) => wrap(async () => ({
        snapshot: await call(repoPath, 'repository.changeIndex', { file, action, expected })
      })),
      executePlan: (repoPath, title, steps, confirmations, expected) =>
        mutation(repoPath, 'plan.execute', { title, steps, confirmations, expected }),
      rollback: (repoPath, record, expected) =>
        mutation(repoPath, 'recovery.rollback', { recordId: record.id, expected })
    }
  }
  return { createGitService, rpc, call, close }
}

module.exports = { ...createSession(), createSession }
