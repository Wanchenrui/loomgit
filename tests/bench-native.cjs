const assert = require('node:assert/strict')
const fs = require('node:fs')
const os = require('node:os')
const path = require('node:path')
const { execFileSync } = require('node:child_process')
const { setTimeout: sleep } = require('node:timers/promises')

const target = process.env.CARGO_TARGET_DIR || path.resolve(__dirname, '../target')
process.env.LOOMGIT_DAEMON = process.argv[2] || process.env.LOOMGIT_DAEMON ||
  path.join(target, 'release', process.platform === 'win32' ? 'loomgit-daemon.exe' : 'loomgit-daemon')
const { rpc, close } = require('./native-service.cjs')

async function timed(action) {
  const start = performance.now()
  const result = await action()
  return { result, ms: Number((performance.now() - start).toFixed(3)) }
}

async function sample(action, prepare) {
  const times = []
  for (let i = 0; i < 25; i++) {
    if (prepare) prepare(i)
    times.push((await timed(action)).ms)
  }
  const sorted = [...times].sort((a, b) => a - b)
  return { n: times.length, p50: sorted[12], p95: sorted[23], max: sorted[24],
    ...(process.env.LOOMGIT_BENCH_SAMPLES === '1' ? { samples: times } : {}) }
}

async function benchmark() {
  const base = fs.realpathSync(os.tmpdir())
  const repoPath = fs.mkdtempSync(path.join(base, 'loomgit-bench-'))
  const git = (...args) => execFileSync('git', args, { cwd: repoPath, encoding: 'utf8', stdio: ['ignore', 'pipe', 'pipe'] })
  const call = (method, params = {}) => rpc(method, { repoPath, ...params })
  const release = path.join(repoPath, '.git', 'bench-fetch-release')
  const shellPath = file => "'" + file.split(path.sep).join('/').replaceAll("'", `'"'"'`) + "'"
  const eol = process.env.LOOMGIT_BENCH_CRLF === '1' ? '\r\n' : '\n'
  let expectedPatch
  const filename = 'source.txt'
  const request = { kind: 'worktree', path: filename }
  const read = async () => {
    const { text } = await call('repository.diff', { request })
    // Git also prints the enclosing function in some hunk headings. Compare both ranges and every content byte.
    assert.equal(text.replace(/^(@@ .*? @@).*$/gm, '$1'), expectedPatch)
    return text
  }
  try {
    git('init', '-b', 'main')
    git('config', 'core.autocrlf', eol === '\r\n' ? 'true' : 'false')
    git('config', 'user.name', 'LoomGit Bench')
    git('config', 'user.email', 'bench@example.invalid')
    git('config', 'commit.gpgsign', 'false')
    const source = Array.from({ length: 160 }, (_, i) => 'line ' + i).join(eol) + eol
    fs.writeFileSync(path.join(repoPath, filename), source)
    git('add', '--', filename)
    git('commit', '-m', 'baseline')
    git('remote', 'add', 'origin', '.')
    git('config', 'branch.main.remote', 'origin')
    git('config', 'branch.main.merge', 'refs/heads/main')
    git('fetch', 'origin')
    const marker = path.join(repoPath, '.git', 'bench-fetch-ready')
    // Keep the remote helper waiting until every sample has actually completed.
    // The bound also releases Git if the benchmark process exits unexpectedly.
    const gate = 'n=0; while ! test -f ' + shellPath(release) + ' && test "$n" -lt 90; do sleep 1; n=$((n+1)); done'
    git('config', 'remote.origin.uploadpack', 'echo ready > ' + shellPath(marker) + ' && { ' + gate + '; } && git-upload-pack')
    const file = path.join(repoPath, filename)
    const oracle = () => git('diff', '--full-index', '--', filename).replace(/^(@@ .*? @@).*$/gm, '$1')
    const variants = ['revised line 75', 'changed line 75'].map(line => {
      const content = source.replace('line 75' + eol, line + eol)
      fs.writeFileSync(file, content)
      return { content, patch: oracle() }
    })
    expectedPatch = variants[1].patch
    assert.match(expectedPatch, /\+changed line 75/)

    const init = await timed(() => rpc('initialize', {}))
    const { result: snapshot, ms: openMs } = await timed(() => call('repository.open'))
    const first = await timed(read)
    const warm = await sample(read)
    let finished = false
    const fetch = call('plan.execute', { title: 'bench fetch', steps: [{ operation: 'fetch' }], expected: snapshot })
      .then(result => { finished = true; return result })
    const started = performance.now()
    while (!fs.existsSync(marker)) {
      if (finished) throw new Error('Fetch did not start: ' + JSON.stringify(await fetch))
      assert.ok(performance.now() - started < 30000, 'Timed out waiting for git-upload-pack')
      await sleep(25)
    }
    const initialized = await sample(() => rpc('initialize', {}))
    const recoveryList = await sample(() => call('recovery.list'))
    const fetching = await sample(read)
    const changing = await sample(read, i => {
      const variant = variants[i % variants.length]
      fs.writeFileSync(file, variant.content)
      expectedPatch = variant.patch
    })
    const active = !finished
    fs.writeFileSync(release, 'done')
    const outcome = await fetch
    assert.equal(outcome.ok, true, outcome.message)
    console.log(JSON.stringify({
      daemon: process.env.LOOMGIT_DAEMON, version: init.result.version,
      fileLines: 160, worktreeEol: eol === '\r\n' ? 'CRLF' : 'LF', spawnAndInitializeMs: init.ms, openMs, firstDiffMs: first.ms,
      diffIndexHeader: first.result.split('\n').find(line => line.startsWith('index ')),
      warmDiffMs: warm, initializeDuringFetchMs: initialized, recoveryListDuringFetchMs: recoveryList,
      diffDuringFetchMs: fetching, editedDiffDuringFetchMs: changing, fetchActiveThroughLastDiff: active,
    }, null, 2))
    assert.equal(active, true, 'Fetch finished before the last measured diff')
  } finally {
    if (fs.existsSync(path.dirname(release))) fs.writeFileSync(release, 'done')
    await close()
    const root = fs.realpathSync(repoPath)
    assert.equal(path.dirname(root), base)
    assert.ok(path.basename(root).startsWith('loomgit-bench-'))
    fs.rmSync(root, { recursive: true, force: true, maxRetries: 3 })
  }
}

benchmark().catch(error => { console.error(error); process.exitCode = 1 })
