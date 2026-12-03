// Run by bench-desktop.ps1 against the WebView2 instance it launched.
const assert = require('node:assert/strict')
const { setTimeout: sleep } = require('node:timers/promises')

const [port, repo, mode, epoch] = process.argv.slice(2)
const elapsed = () => Date.now() - Number(epoch)
async function until(read, label) {
  while (elapsed() < 45000) {
    const result = await read()
    if (result) return result
    await sleep(10)
  }
  throw new Error('Timed out waiting for ' + label)
}

async function benchmark() {
  const target = await until(async () => {
    try {
      const response = await fetch('http://127.0.0.1:' + port + '/json/list')
      return (await response.json()).find(t => t.type === 'page' && t.url.includes('tauri.localhost'))
    } catch { return null }
  }, 'the app WebView')
  const ws = new WebSocket(target.webSocketDebuggerUrl)
  await new Promise((resolve, reject) => { ws.onopen = resolve; ws.onerror = reject })
  let id = 0
  const pending = new Map()
  ws.onmessage = ({ data }) => {
    const reply = JSON.parse(data)
    const complete = pending.get(reply.id)
    if (complete) { pending.delete(reply.id); complete(reply) }
  }
  async function evaluate(expression) {
    const key = ++id
    const reply = new Promise(resolve => pending.set(key, resolve))
    ws.send(JSON.stringify({ id: key, method: 'Runtime.evaluate', params: { expression, returnByValue: true, awaitPromise: true } }))
    const { result, error } = await reply
    if (error || result.exceptionDetails) throw new Error(JSON.stringify(error || result.exceptionDetails))
    return result.result.value
  }
  try {
    await until(() => evaluate('!!document.querySelector(".lg-connect input, .lg-repo-label")'), 'the React workbench')
    if (mode === 'Ready') return
    const observedReactMs = elapsed()
    if (mode === 'Invalid') await until(() => evaluate('!!document.querySelector(".lg-alert")'), 'repository error')
    if (['Legacy', 'Idle', 'Invalid'].includes(mode)) {
      await evaluate(`const field = document.querySelector('.lg-connect input');
        Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value').set.call(field, ${JSON.stringify(repo)});
        field.dispatchEvent(new Event('input', {bubbles: true}));`)
      await until(() => evaluate('!document.querySelector(".lg-connect form button").disabled'), 'enabled Open button')
      await evaluate('document.querySelector(".lg-connect form").requestSubmit()')
    }
    await until(() => evaluate(`document.querySelector('.lg-repo-label')?.title.toLowerCase() === ${JSON.stringify(repo.toLowerCase())}`), 'the selected repository')
    const repositoryVisibleMs = elapsed()
    const rpc = await evaluate("window.__TAURI_INTERNALS__.invoke('rpc', {frame:{jsonrpc:'2.0',method:'initialize',params:{},id:137}})")
    assert.equal(rpc.id, 137)
    assert.ok(rpc.result.methods.includes('repository.diff'))

    const file = process.env.LOOMGIT_BENCH_FILE
    if (file) {
      const git = (...args) => require('node:child_process').execFileSync('git', ['-C', repo, ...args], { encoding: 'utf8', windowsHide: true })
      const head = git('rev-parse', 'HEAD').trim()
      await evaluate('document.querySelector("[data-section=history]").click()')
      await until(() => evaluate(`(() => {
        const row = [...document.querySelectorAll('.lg-row')].find(row => {
          const hash = row.querySelector('small')?.textContent
          return hash && ${JSON.stringify(head)}.startsWith(hash)
        })
        if (row) row.click()
        return !!row
      })()`), 'the selected commit')
      await until(() => evaluate(`!![...document.querySelectorAll('.lg-file-filter option')].find(o => o.value === ${JSON.stringify(file)})`), 'the requested file')
      await evaluate(`const select = document.querySelector('.lg-file-filter select'); select.value = ${JSON.stringify(file)}; select.dispatchEvent(new Event('change', {bubbles: true}))`)
      await until(() => evaluate("document.querySelectorAll('.lg-diff .lg-patch').length === 1"), 'the rendered file diff')
      const frame = { jsonrpc: '2.0', id: 138, method: 'repository.diff', params: { repoPath: repo, request: { kind: 'commit', hash: head, path: file } } }
      const patch = await evaluate(`window.__TAURI_INTERNALS__.invoke('rpc', {frame:${JSON.stringify(frame)}})`)
      assert.equal(patch.result.text, git('show', '--format=', '--root', '--diff-merges=first-parent', '--find-renames', '--no-color', '--no-ext-diff', '--no-textconv', head, '--', file))
    }
    const navigation = await evaluate(`({origin: performance.timeOrigin,
      dom: performance.getEntriesByType('navigation')[0].domContentLoadedEventEnd,
      react: performance.getEntriesByName('loomgit.react-commit')[0]?.startTime})`)
    const sinceLaunch = value => Math.round(navigation.origin + value - Number(epoch))
    console.log(JSON.stringify({ observedReactMs, navigationMs: sinceLaunch(0), domMs: sinceLaunch(navigation.dom),
      reactCommitMs: navigation.react == null ? null : sinceLaunch(navigation.react), repositoryVisibleMs,
      version: rpc.result.version, verifiedFile: file }))
  } finally {
    if (mode !== 'Ready') {
      await evaluate("setTimeout(() => window.__TAURI_INTERNALS__.invoke('plugin:window|close', {label:'main'}), 0); true").catch(() => {})
    }
    ws.close()
  }
}

const timeout = setTimeout(() => { console.error('Desktop probe exceeded 50 seconds'); process.exit(1) }, 50000)
benchmark().catch(error => { console.error(error); process.exitCode = 1 }).finally(() => clearTimeout(timeout))
