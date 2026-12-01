const assert = require('node:assert/strict')
const fs = require('node:fs/promises')
const os = require('node:os')
const path = require('node:path')
const { setTimeout: delay } = require('node:timers/promises')
const { after, test } = require('node:test')
const { gitAt } = require('../app/desktop/git-repository.cjs')
const { close, call, createGitService, createSession, rpc } = require('./native-service.cjs')
after(close)

async function fixture(t) {
  const cwd = await fs.mkdtemp(path.join(os.tmpdir(), '织仓-native-'))
  t.after(() => fs.rm(cwd, { recursive: true, force: true, maxRetries: 8, retryDelay: 100 }))
  const git = gitAt(cwd)
  await git(['init', '-b', 'main'])
  await git(['config', 'user.name', 'Native fixture'])
  await git(['config', 'user.email', 'native@example.invalid'])
  await git(['config', 'core.autocrlf', 'false'])
  await git(['config', 'commit.gpgsign', 'false'])
  await fs.writeFile(path.join(cwd, 'file.txt'), 'base\n')
  await git(['add', 'file.txt'])
  await git(['commit', '-m', 'initial'])
  await fs.appendFile(path.join(cwd, 'file.txt'), 'change\n')
  return { cwd, git, service: createGitService() }
}

test('native journal failure leaves the original index, HEAD and working file intact', async t => {
  const { cwd, git, service } = await fixture(t)
  const before = await service.getSnapshot(cwd)
  const folder = path.join(cwd, '.git', 'loomgit')
  await fs.mkdir(folder, { recursive: true })
  await fs.writeFile(path.join(folder, 'records'), 'occupied')
  const result = await service.executePlan(cwd, '保存失败', [{ operation: 'commit', params: { message: 'blocked' } }], {}, before)
  assert.equal(result.ok, false)
  assert.match(result.warning, /恢复记录写入失败/)
  assert.equal((await git(['rev-parse', 'HEAD'])).trim(), before.head)
  assert.equal(await git(['diff', '--cached']), '')
  assert.equal(await fs.readFile(path.join(cwd, 'file.txt'), 'utf8'), 'base\nchange\n')
  assert.equal(await fs.readFile(path.join(folder, 'records'), 'utf8'), 'occupied')
})

test('native writer coordinates aliases, keeps index.lock and permits reads during backoff', async t => {
  const { cwd, git, service } = await fixture(t)
  const alias = path.join(cwd, 'sub')
  await fs.mkdir(alias)
  await Promise.all([service.getSnapshot(cwd), service.getSnapshot(alias)])
  const otherProcess = createSession()
  t.after(() => otherProcess.close())
  const otherService = otherProcess.createGitService()
  await otherService.getSnapshot(alias)
  const indexLock = path.join(cwd, '.git', 'index.lock')
  await fs.writeFile(indexLock, 'external holder')
  const first = service.changeIndex(cwd, 'file.txt', 'stage')
  try {
    const lock = path.join(cwd, '.git', 'loomgit', 'transaction.lock')
    for (let i = 0; i < 200; i++) {
      try { await fs.stat(lock); break } catch (error) { if (error.code !== 'ENOENT') throw error }
      await delay(10)
    }
    const [other, diff] = await Promise.all([
      otherService.changeIndex(alias, 'file.txt', 'stage'),
      service.inspectDiff(alias, { kind: 'worktree', path: 'file.txt' })
    ])
    assert.equal(other.ok, false)
    assert.match(other.diagnosis.evidence, /正在执行另一项操作/)
    assert.match(diff.text, /\+change/)
    assert.equal(await fs.readFile(indexLock, 'utf8'), 'external holder')
  } finally {
    await fs.unlink(indexLock)
    const staged = await first
    assert.equal(staged.ok, true, staged.diagnosis?.evidence)
  }
  assert.match(await git(['diff', '--cached']), /\+change/)
})

test('daemon reads its durable recovery record after reopen and rejects a second rollback', async t => {
  const { cwd, service } = await fixture(t)
  const before = await service.getSnapshot(cwd)
  const { recovery } = await service.executePlan(cwd, '提交', [{ operation: 'commit', params: { message: 'saved' } }], {}, before)
  await rpc('repository.open', { repoPath: cwd })
  const records = await call(cwd, 'recovery.list')
  assert.equal(records[0].id, recovery.id)
  assert.equal(records[0].status, 'ready')
  assert.equal((await service.rollback(cwd, records[0])).ok, true)
  assert.equal((await service.rollback(cwd, records[0])).ok, false)
  assert.equal((await call(cwd, 'recovery.list'))[0].status, 'completed')
})

test('a skipped pull preserves the staged and working versions at the first actual local write', async t => {
  const { cwd, git, service } = await fixture(t)
  const pull = { operation: 'pull', params: { skipWithoutUpstream: true } }
  const skipped = await service.executePlan(cwd, '首次发布前预检', [pull])
  assert.equal(skipped.ok, true)
  assert.equal(skipped.recovery.status, 'remote')
  assert.equal(skipped.recovery.backupRef, undefined)
  await git(['add', 'file.txt'])
  await fs.appendFile(path.join(cwd, 'file.txt'), 'unstaged\n')
  const before = await service.getSnapshot(cwd)
  const run = await service.executePlan(cwd, '跳过同步后提交', [
    pull, { operation: 'commit', params: { message: 'staged only', stagedOnly: true } }
  ], {}, before)
  assert.equal(run.ok, true, run.diagnosis?.evidence)
  assert.ok(run.recovery.stashRef)
  const back = await service.rollback(cwd, run.recovery, run.snapshot)
  assert.equal(back.ok, true, back.diagnosis?.evidence)
  assert.deepEqual(back.snapshot.files, before.files)
  assert.equal(await git(['show', ':file.txt']), 'base\nchange\n')
  assert.equal(await fs.readFile(path.join(cwd, 'file.txt'), 'utf8'), 'base\nchange\nunstaged\n')
})
