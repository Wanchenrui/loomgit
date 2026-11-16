const assert = require('node:assert/strict')
const fs = require('node:fs/promises')
const os = require('node:os')
const path = require('node:path')
const { test } = require('node:test')
const { gitAt } = require('../desktop/git-repository.cjs')
const { createGitService, validateRemoteUrl } = require('../desktop/git-service.cjs')
const { recoveryStore } = require('../desktop/storage.cjs')
const { planRisk, previewStep, stepCommands } = require('../shared/plan.mjs')
const { diagnoseGitError } = require('../shared/diagnostics.mjs')

async function fixture(t) {
  const root = await fs.mkdtemp(path.join(os.tmpdir(), 'loomgit-test-'))
  t.after(() => fs.rm(root, { recursive: true, force: true }))
  return root
}

async function repository(t, { empty = false, name = '工作 repo', format = 'sha1' } = {}) {
  const root = await fixture(t)
  const cwd = path.join(root, name)
  const git = gitAt(cwd)
  await fs.mkdir(cwd)
  await git(['init', '-b', 'main', `--object-format=${format}`])
  await git(['config', 'user.name', '织仓测试'])
  await git(['config', 'user.email', 'loomgit@example.invalid'])
  await git(['config', 'core.autocrlf', 'false'])
  await git(['config', 'commit.gpgsign', 'false'])
  const write = (file, text) => fs.writeFile(path.join(cwd, file), text)
  const commit = async (file, text, message) => {
    await write(file, text)
    await git(['add', '--', file])
    await git(['commit', '-m', message])
    return (await git(['rev-parse', 'HEAD'])).trim()
  }
  if (!empty) await commit('tracked.txt', 'base\n', 'initial')
  return { root, cwd, git, write, commit }
}

function serviceWithRecords() {
  const records = new Map()
  return { records, service: createGitService({ onRecord: async (record) => records.set(record.id, structuredClone(record)) }) }
}

function assertOk(result) {
  assert.equal(result.ok, true, result.diagnosis?.evidence ?? result.message)
}

test('opens an unborn repository from a subdirectory and commits only staged paths', async (t) => {
  const { cwd, git, write } = await repository(t, { empty: true })
  await fs.mkdir(path.join(cwd, 'sub'))
  await write('测试 file.txt', 'selected\n')
  await write('other.txt', 'not selected\n')
  const service = createGitService()
  const opened = await service.openRepository(path.join(cwd, 'sub'))
  assertOk(opened)
  assert.equal(opened.snapshot.path, await fs.realpath(cwd))
  assert.equal(opened.snapshot.head, '')
  assert.equal(opened.snapshot.commits.length, 0)
  assert.deepEqual((await service.executePlan(cwd, 'reflog', [{ operation: 'reflog' }])).entries, [])
  assert.match((await service.inspectDiff(cwd, { kind: 'worktree', path: '测试 file.txt' })).text, /\+selected/)
  assertOk(await service.changeIndex(cwd, '测试 file.txt', 'stage', opened.snapshot))
  assertOk(await service.changeIndex(cwd, '测试 file.txt', 'unstage', opened.snapshot))
  assert.equal((await git(['diff', '--cached', '--name-only'])).trim(), '')
  assertOk(await service.changeIndex(cwd, '测试 file.txt', 'stage', opened.snapshot))
  const result = await service.executePlan(cwd, '首个提交', [{ operation: 'commit', params: { message: '首个提交', stagedOnly: true } }], {}, opened.snapshot)
  assertOk(result)
  assert.equal(result.snapshot.commits[0].message, '首个提交')
  assert.deepEqual(result.snapshot.files.map((file) => file.path), ['other.txt'])
  assert.match((await service.inspectDiff(cwd, { kind: 'commit', hash: result.snapshot.head })).text, /\+selected/)
  assert.equal(result.recovery.status, 'recorded')
})

test('keeps the index separate from unstaged and untracked files through commit and rollback', async (t) => {
  const { cwd, git, write } = await repository(t)
  const { service, records } = serviceWithRecords()
  await write('tracked.txt', 'base\nstaged\n')
  await git(['add', 'tracked.txt'])
  await write('tracked.txt', 'base\nstaged\nunstaged\n')
  await write('尚未跟踪.txt', 'untracked\n')
  const before = await service.getSnapshot(cwd)
  const staged = await service.inspectDiff(cwd, { kind: 'staged', path: 'tracked.txt' })
  const working = await service.inspectDiff(cwd, { kind: 'worktree', path: 'tracked.txt' })
  assert.match(staged.text, /\+staged/)
  assert.doesNotMatch(staged.text, /\+unstaged/)
  assert.match(working.text, /\+unstaged/)

  const result = await service.executePlan(cwd, 'commit', [{ operation: 'commit', params: { stagedOnly: true, message: 'stage only' } }], {}, before)
  assertOk(result)
  assert.notEqual(result.snapshot.head, before.head)
  assert.equal((await git(['show', 'HEAD:tracked.txt'])).trim(), 'base\nstaged')
  assert.equal((await git(['stash', 'list'])).trim(), '')
  assert.ok(result.recovery.stashRef)
  await write('another.txt', 'later work\n')
  const undone = await service.rollback(cwd, records.get(result.recovery.id), result.snapshot)
  assertOk(undone)
  assert.equal(undone.snapshot.head, before.head)
  assert.deepEqual(undone.snapshot.files, before.files)
  assert.equal((await git(['show', ':tracked.txt'])).trim(), 'base\nstaged')
  assert.equal(await fs.readFile(path.join(cwd, 'tracked.txt'), 'utf8'), 'base\nstaged\nunstaged\n')
  const rollbackWorktree = undone.recovery.protectedChanges.at(-1)
  assert.equal((await git(['show', `${rollbackWorktree}^3:another.txt`])).trim(), 'later work')
})

test('restores the original checkout and prior tips of existing branches', async (t) => {
  const { cwd, git, commit } = await repository(t)
  const { service } = serviceWithRecords()
  await git(['branch', 'release'])
  await git(['switch', '-c', 'feature'])
  const feature = await commit('feature.txt', 'feature\n', 'feature')
  const release = (await git(['rev-parse', 'release'])).trim()
  const result = await service.executePlan(cwd, 'integrate', [
    { operation: 'switch', params: { branch: 'release' } },
    { operation: 'merge', params: { target: 'feature' } },
    { operation: 'branch', params: { branch: 'new-work' } },
  ])
  assertOk(result)
  assert.equal(result.snapshot.currentBranch, 'new-work')
  assert.equal((await git(['rev-parse', 'release'])).trim(), feature)
  const undone = await service.rollback(cwd, result.recovery, result.snapshot)
  assertOk(undone)
  assert.equal(undone.snapshot.currentBranch, 'feature')
  assert.equal((await git(['rev-parse', 'release'])).trim(), release)
  assert.equal((await git(['rev-parse', 'new-work'])).trim(), feature)
})

test('aborts a conflict from the recorded plan and keeps the original dirty worktree', async (t) => {
  const { cwd, git, commit, write } = await repository(t)
  const { service } = serviceWithRecords()
  await git(['switch', '-c', 'side'])
  await commit('tracked.txt', 'side\n', 'side')
  await git(['switch', 'main'])
  const main = await commit('tracked.txt', 'main\n', 'main')
  await write('untracked.txt', 'keep\n')
  const result = await service.executePlan(cwd, 'merge', [{ operation: 'merge', params: { target: 'side' } }])
  assert.equal(result.ok, false)
  assert.equal(result.snapshot.operationInProgress, 'merge')
  assert.equal(result.recovery.status, 'failed')
  await write('tracked.txt', 'manual conflict edit\n')
  const undone = await service.rollback(cwd, result.recovery, result.snapshot)
  assertOk(undone)
  assert.equal(undone.snapshot.operationInProgress, null)
  assert.equal(undone.snapshot.head, main)
  assert.equal(await fs.readFile(path.join(cwd, 'untracked.txt'), 'utf8'), 'keep\n')
  assert.equal((await git(['show', `${undone.recovery.conflictRef}:tracked.txt`])).trim(), 'manual conflict edit')
})

test('refuses stale plans and stale recovery records without moving the newer commit', async (t) => {
  const { cwd, git, commit } = await repository(t)
  const { service } = serviceWithRecords()
  const initial = await service.getSnapshot(cwd)
  await commit('second.txt', 'second\n', 'second')
  const stale = await service.executePlan(cwd, 'stale', [{ operation: 'reset-hard', params: { target: 'HEAD~1' } }], { destructive: true }, initial)
  assert.equal(stale.ok, false)
  assert.match(stale.diagnosis.evidence, /HEAD 已变化/)
  const result = await service.executePlan(cwd, 'branch', [{ operation: 'branch', params: { branch: 'new' } }])
  assertOk(result)
  const head = await commit('third.txt', 'third\n', 'third')
  const blocked = await service.rollback(cwd, result.recovery, await service.getSnapshot(cwd))
  assert.equal(blocked.ok, false)
  assert.equal((await git(['rev-parse', 'HEAD'])).trim(), head)
})

test('serializes repository mutations across aliases and persists failure before a commit can run', async (t) => {
  const { cwd, git, write } = await repository(t)
  await fs.mkdir(path.join(cwd, 'sub'))
  await write('tracked.txt', 'edited\n')
  const initial = (await git(['rev-parse', 'HEAD'])).trim()
  let entered
  let release
  const pending = new Promise((resolve) => { entered = resolve })
  const hold = new Promise((resolve) => { release = resolve })
  const service = createGitService({ onRecord: async () => {
    entered()
    await hold
    throw new Error('test history unavailable')
  } })
  const execution = service.executePlan(cwd, 'commit', [{ operation: 'commit', params: { message: 'blocked' } }])
  await pending
  try {
    const competing = await service.changeIndex(path.join(cwd, 'sub'), 'tracked.txt', 'stage')
    assert.equal(competing.ok, false)
    assert.match(competing.diagnosis.evidence, /正在执行另一项操作/)
  } finally { release() }
  const result = await execution
  assert.equal(result.ok, false)
  assert.match(result.warning, /恢复记录写入失败/)
  assert.equal((await git(['rev-parse', 'HEAD'])).trim(), initial)
  assert.equal((await git(['diff', '--cached'])).trim(), '')
  assert.equal(await fs.readFile(path.join(cwd, 'tracked.txt'), 'utf8'), 'edited\n')
})

test('keeps an ignored file when a hard reset target would overwrite it', async (t) => {
  const { cwd, git, commit, write } = await repository(t)
  const service = createGitService()
  const target = await commit('config.env', 'tracked\n', 'old config')
  await git(['rm', 'config.env'])
  await commit('.gitignore', 'config.env\n', 'ignore environment')
  await write('config.env', 'local\n')
  const before = await service.getSnapshot(cwd)
  const result = await service.executePlan(cwd, 'reset', [{ operation: 'reset-hard', params: { target } }], { destructive: true }, before)
  assert.equal(result.ok, false)
  assert.match(result.diagnosis.evidence, /config\.env/)
  assert.equal(await fs.readFile(path.join(cwd, 'config.env'), 'utf8'), 'local\n')
  assert.equal((await service.getSnapshot(cwd)).head, before.head)
})

test('uses the reviewed remote lease after an in-plan fetch and supports a non-origin upstream', async (t) => {
  const { root, cwd, git } = await repository(t)
  const bare = path.join(root, 'remote.git')
  const peer = path.join(root, 'peer')
  await gitAt(root)(['init', '--bare', '-b', 'main', bare])
  await git(['remote', 'add', 'team', bare])
  await git(['push', '-u', 'team', 'HEAD:refs/heads/main'])
  const service = createGitService()
  const before = await service.getSnapshot(cwd)
  assert.equal(before.defaultRemote, 'team')
  await gitAt(root)(['clone', bare, peer])
  const other = gitAt(peer)
  await fs.writeFile(path.join(peer, 'peer.txt'), 'peer\n')
  await other(['add', 'peer.txt'])
  await other(['-c', 'user.name=Peer', '-c', 'user.email=peer@example.invalid', '-c', 'commit.gpgsign=false', 'commit', '-m', 'peer'])
  await other(['push'])
  const remoteHead = (await other(['rev-parse', 'HEAD'])).trim()
  const steps = [{ operation: 'fetch' }, { operation: 'push', params: { forceWithLease: true } }]
  const blocked = await service.executePlan(cwd, 'lease', steps, { rewrite: true }, before)
  assert.equal(blocked.ok, false)
  assert.equal(blocked.diagnosis.code, 'REMOTE_DIVERGED')
  assert.ok(blocked.logs.some((line) => line.includes(`--force-with-lease=refs/heads/main:${before.upstream.head}`)))
  assert.equal(blocked.snapshot.upstream.head, remoteHead)
  const pull = await service.executePlan(cwd, 'fast forward', [{ operation: 'pull' }], {}, blocked.snapshot)
  assertOk(pull)
  assert.equal(pull.snapshot.head, remoteHead)
})

test('leaves the user stash intact when protecting changes and can recover a popped stash', async (t) => {
  const { cwd, git, write } = await repository(t)
  const { service } = serviceWithRecords()
  await write('tracked.txt', 'saved by user\n')
  await git(['add', 'tracked.txt'])
  await git(['stash', 'push', '-m', 'user stash'])
  const stash = (await git(['rev-parse', 'refs/stash'])).trim()
  await write('local.txt', 'existing work\n')
  const result = await service.executePlan(cwd, 'pop', [{ operation: 'stash-pop' }])
  assertOk(result)
  assert.equal((await git(['stash', 'list'])).trim(), '')
  assert.equal((await git(['rev-parse', result.recovery.protectedChanges.at(-1)])).trim(), stash)
  const undone = await service.rollback(cwd, result.recovery, result.snapshot)
  assertOk(undone)
  assert.deepEqual(undone.snapshot.files.map((file) => file.path), ['local.txt'])
})

test('supports a detached SHA-256 checkout and exposes its reflog', async (t) => {
  const { cwd, git, commit } = await repository(t, { format: 'sha256' })
  const head = await commit('next.txt', 'next\n', 'next')
  await git(['switch', '--detach', head])
  const service = createGitService()
  const before = await service.getSnapshot(cwd)
  assert.equal(before.detached, true)
  assert.equal(before.head.length, 64)
  assert.ok(before.commits[0].refs.includes('HEAD'))
  const result = await service.executePlan(cwd, 'reset', [{ operation: 'reset-soft', params: { target: 'HEAD~1' } }], { rewrite: true }, before)
  assertOk(result)
  const undone = await service.rollback(cwd, result.recovery, result.snapshot)
  assertOk(undone)
  assert.equal(undone.snapshot.head, head)
  assert.equal(undone.snapshot.detached, true)
  assert.ok((await service.readReflog(cwd)).entries.some((entry) => entry.hash === head))
})

test('serializes history updates, preserves unopened repositories, and merges legacy aliases', async (t) => {
  const root = await fixture(t)
  const filename = path.join(root, 'history.json')
  const first = path.join(root, 'one')
  const second = path.join(root, 'two')
  const alias = path.join(first, 'nested')
  await fs.writeFile(filename, JSON.stringify({ legacyKey: [{ id: 'old', repoPath: alias }], untouchedKey: [{ id: 'elsewhere', repoPath: second }] }))
  const store = recoveryStore(() => filename)
  await Promise.all([
    store.put({ id: 'current', repoPath: first, status: 'ready' }, alias),
    store.put({ id: 'current', repoPath: first, status: 'completed' }, alias),
  ])
  const afterRestart = recoveryStore(() => filename)
  assert.deepEqual((await afterRestart.list(first)).map(({ id, status }) => [id, status]), [['current', 'completed'], ['old', undefined]])
  assert.deepEqual((await afterRestart.list(second)).map((record) => record.id), ['elsewhere'])
  await fs.writeFile(filename, '{invalid')
  await assert.rejects(afterRestart.put({ id: 'rejected', repoPath: first }))
  assert.equal(await fs.readFile(filename, 'utf8'), '{invalid')
})

test('shares argument previews and redacts recognized credentials in diagnostic evidence', () => {
  const step = { operation: 'push', params: { forceWithLease: true } }
  const context = { remote: 'team', pushRef: 'refs/heads/release', lease: 'abcd' }
  assert.equal(planRisk([step]), 'danger')
  assert.equal(previewStep(step, context), `git ${stepCommands(step, context)[0].join(' ')}`)
  assert.equal(validateRemoteUrl('ssh://git@example.invalid/team/repo.git'), 'ssh://git@example.invalid/team/repo.git')
  assert.throws(() => validateRemoteUrl('https://alice:secret@example.invalid/team/repo.git'))
  const diagnosis = diagnoseGitError('fatal: Authentication failed for https://alice:secret@example.invalid/team/repo.git?token=abc')
  assert.equal(diagnosis.code, 'AUTH_FAILED')
  assert.doesNotMatch(diagnosis.evidence, /alice|secret|abc/)
})
