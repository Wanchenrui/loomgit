const { randomUUID } = require('node:crypto')
const fs = require('node:fs/promises')
const os = require('node:os')
const path = require('node:path')
const { hasConflicts, readState, requireCheckout, sameCheckout } = require('./git-repository.cjs')

const statusFields = (state) => ({ head: state.head, currentBranch: state.currentBranch, detached: state.detached })
const readRef = (git, ref) => git(['rev-parse', '--verify', '-q', ref], { allow: [1] }).then((value) => value.trim())

function recoveryRecord(repo, before, title) {
  return {
    version: 2, id: randomUUID(), repoPath: repo.cwd, title, createdAt: new Date().toISOString(),
    preHead: before.head, branch: before.currentBranch, preDetached: before.detached,
    status: 'running', commands: [], protectedChanges: [], summary: '正在执行，恢复资料将随操作写入。',
  }
}

async function protectWorktree(repo, state, ref, onSaved) {
  if (!state.files.length) return ''
  if (state.files.some((file) => file.dirtySubmodule)) throw new Error('子模块有未提交改动，请先在子模块中提交或暂存，再处理父仓库。')
  if (hasConflicts(state)) throw new Error('工作区还有未合并文件，无法保存完整现场。')
  if (!state.head) throw new Error('仓库尚无首个提交，Git 无法暂存整个工作区。')
  const git = repo.git
  const previous = await readRef(git, 'refs/stash')
  await git(['stash', 'push', '--include-untracked', '-m', `LoomGit ${ref}`])
  const current = await readRef(git, 'refs/stash')
  if (!current || current === previous) throw new Error('Git 未生成新的暂存快照，请检查工作区状态。')
  const subject = await git(['log', '-1', '--format=%s', current, '--'])
  if (!subject.trimEnd().endsWith(`LoomGit ${ref}`)) throw new Error('暂存列表同时发生了其他变化，请核对 Git stash 记录。')
  await git(['update-ref', ref, current])
  await onSaved(current)
  if (await readRef(git, 'refs/stash') === current) await git(['stash', 'drop', 'stash@{0}'])
  return current
}

async function restoreWorktree(git, ref) {
  await git(['stash', 'apply', '--index', ref])
}

async function saveConflictFiles(git, head, ref) {
  // A separate index captures the files as edited without replacing conflict stages.
  const directory = await fs.mkdtemp(path.join(os.tmpdir(), 'loomgit-conflict-'))
  const indexFile = path.join(directory, 'index')
  const snapshot = (args) => git(['-c', 'core.splitIndex=false', ...args], { indexFile })
  try {
    await snapshot(['read-tree', head])
    await snapshot(['add', '-A'])
    const tree = (await snapshot(['write-tree'])).trim()
    const commit = (await git([
      '-c', 'user.name=LoomGit', '-c', 'user.email=loomgit@localhost', '-c', 'commit.gpgSign=false',
      'commit-tree', tree, '-p', head, '-m', 'LoomGit: working files before conflict rollback',
    ])).trim()
    await git(['update-ref', ref, commit])
  } finally {
    await fs.rm(indexFile, { force: true })
    await fs.rm(`${indexFile}.lock`, { force: true })
    await fs.rmdir(directory)
  }
}

async function guardIgnoredFiles(git, target) {
  const ignored = (await git(['ls-files', '-z', '--others', '--ignored', '--exclude-standard'])).split('\0').filter(Boolean)
  if (!ignored.length) return
  const fileKeys = (name) => process.platform === 'win32' ? name.toLowerCase() : name
  const paths = new Set(ignored.map((name) => fileKeys(name.replace(/\/$/, ''))))
  const ancestors = new Set()
  for (const name of paths) {
    for (let index = name.indexOf('/'); index !== -1; index = name.indexOf('/', index + 1)) ancestors.add(name.slice(0, index))
  }
  const tracked = (await git(['ls-tree', '-r', '-z', '--name-only', target])).split('\0').filter(Boolean)
  for (const file of tracked) {
    const name = fileKeys(file)
    let collision = paths.has(name) || ancestors.has(name)
    for (let index = name.indexOf('/'); !collision && index !== -1; index = name.indexOf('/', index + 1)) collision = paths.has(name.slice(0, index))
    if (collision) throw new Error(`目标版本会覆盖被 Git 忽略的路径：${file}。请先移走该文件或目录。`)
  }
}

async function initialBranchHeads(git, state, refs, steps) {
  const branches = new Set(state.detached ? [] : [state.currentBranch])
  for (const step of steps) {
    if (step.operation === 'switch' || step.operation === 'branch') branches.add(step.params.branch)
  }
  return Object.fromEntries(await Promise.all([...branches].map(async (name) => {
    const ref = `refs/heads/${name}`
    const hash = refs.get(ref)?.hash
    const location = hash && name !== state.currentBranch ? await git(['for-each-ref', '--format=%(worktreepath)', ref]) : ''
    const eligible = Boolean(hash && name !== state.currentBranch && !location.trim())
    return [ref, { before: hash || '', after: hash || '', eligible }]
  })))
}

async function recordOutcome(repo, record, state) {
  record.after = statusFields(state)
  record.afterOperation = state.operationInProgress
  record.afterHasConflicts = hasConflicts(state)
  if (!record.preDetached) record.afterOriginalHead = await readRef(repo.git, `refs/heads/${record.branch}`)
  if (record.branchHeads) {
    await Promise.all(Object.entries(record.branchHeads).map(async ([ref, heads]) => {
      heads.after = await readRef(repo.git, ref)
    }))
  }
}

async function rollback(repo, record, expected, onRecord, progress) {
  if (!record || record.repoPath !== repo.cwd || !['ready', 'failed'].includes(record.status)) {
    throw new Error('这条记录当前无法回滚。')
  }
  if (!/^(?:[a-f0-9]{40}|[a-f0-9]{64})$/i.test(record.preHead)) throw new Error('恢复点缺少有效的提交。')
  const git = repo.git
  let state = await readState(repo)
  requireCheckout(state, expected)
  const detached = record.version === 2 ? record.preDetached : record.branch === 'HEAD'
  const currentOriginalHead = detached ? '' : await readRef(git, `refs/heads/${record.branch}`)
  const affected = Object.entries(record.branchHeads || {}).filter(([, heads]) => heads.eligible && heads.before !== heads.after)
  const conflicts = hasConflicts(state)
  if (record.version === 2) {
    if (!record.after || !sameCheckout(state, record.after) ||
      (!detached && currentOriginalHead !== record.afterOriginalHead)) {
      throw new Error('仓库在这次操作后有新的分支或提交变化。请从记录中的备份引用创建恢复分支，保留后续历史。')
    }
  } else if (state.currentBranch !== record.branch) {
    throw new Error(`恢复点属于 ${record.branch}。请先切回对应分支。`)
  }
  if (record.version === 2 && await readRef(git, record.backupRef) !== record.preHead) throw new Error('找不到对应的备份引用。')
  if ((state.operationInProgress || conflicts) && state.head) await guardIgnoredFiles(git, state.head)
  for (const [ref, heads] of affected) {
    if (await readRef(git, ref) !== heads.after) throw new Error(`${ref.slice('refs/heads/'.length)} 已有后续提交。请从备份引用创建恢复分支。`)
    const location = (await git(['for-each-ref', '--format=%(worktreepath)', ref])).trim()
    if (location && await fs.realpath(location) !== repo.cwd) throw new Error('受影响的分支已在其他工作树检出。')
  }
  const initialWorktree = record.stashRef || record.stashHash
  if (initialWorktree && !await readRef(git, `${initialWorktree}^{commit}`)) throw new Error('找不到执行前的工作区快照。可以从备份引用创建恢复分支。')
  if (state.operationInProgress && state.operationInProgress !== record.afterOperation) throw new Error('仓库有其他进行中的操作，请先处理。')
  if (!state.operationInProgress && conflicts && !record.afterHasConflicts) throw new Error('工作区有其他冲突，请先处理未合并文件。')
  if (state.files.some((file) => file.dirtySubmodule)) throw new Error('子模块有未提交改动，请先保护子模块现场。')
  await guardIgnoredFiles(git, record.preHead)
  if (!detached) {
    if (!currentOriginalHead) throw new Error('原分支已不存在。可以从备份引用创建恢复分支。')
    if (state.detached || state.currentBranch !== record.branch) {
      const location = (await git(['for-each-ref', '--format=%(worktreepath)', `refs/heads/${record.branch}`])).trim()
      if (location && await fs.realpath(location) !== repo.cwd) throw new Error('起始分支已在其他工作树检出。')
      if (currentOriginalHead !== record.preHead) await guardIgnoredFiles(git, currentOriginalHead)
    }
  }

  const id = randomUUID()
  const rescue = `refs/loomgit/rollback/${id}`
  const log = []
  const next = {
    ...record, status: 'rollback-failed', commands: [...record.commands],
    protectedChanges: [...(record.protectedChanges || [])],
    rollbackRefs: [...(record.rollbackRefs || [])],
    summary: '回滚已开始，当前现场的保护引用将在此记录。',
  }
  await onRecord(next)
  try {
    if (state.head) {
      await git(['update-ref', `${rescue}/head`, state.head])
      next.rollbackRef = `${rescue}/head`
      await onRecord(next)
    }
    for (const [index, [ref, heads]] of affected.entries()) {
      const backup = `${rescue}/branch-${index + 1}`
      await git(['update-ref', backup, heads.after])
      next.rollbackRefs.push({ ref, backup })
      await onRecord(next)
    }
    if (state.operationInProgress || conflicts) {
      const ref = `${rescue}/conflict-files`
      await saveConflictFiles(git, state.head, ref)
      next.conflictRef = ref
      await onRecord(next)
      const command = state.operationInProgress ? [state.operationInProgress, '--abort'] : ['reset', '--hard', 'HEAD', '--']
      await git(command)
      log.push(`git ${command.join(' ')}`)
      state = await readState(repo)
    }
    await protectWorktree(repo, state, `${rescue}/worktree`, async () => {
      next.protectedChanges.push(`${rescue}/worktree`)
      await onRecord(next)
    })
    progress('正在恢复起始分支和提交。')
    if (detached) await git(['switch', '--no-overwrite-ignore', '--detach', record.preHead])
    else if (state.detached || state.currentBranch !== record.branch) await git(['switch', '--no-overwrite-ignore', record.branch])
    await git(['reset', '--hard', record.preHead, '--'])
    log.push(`git reset --hard ${record.preHead} --`)
    for (const [ref, heads] of affected) {
      await git(['update-ref', ref, heads.before, heads.after])
      log.push(`git update-ref ${ref} ${heads.before} ${heads.after}`)
    }
    if (initialWorktree) {
      await restoreWorktree(git, initialWorktree)
      log.push('已恢复执行前的暂存区和工作区。')
    }
    next.status = 'completed'
    next.summary = '已恢复起始提交与当时保存的改动。回滚前的新改动可从保护引用另行恢复。'
  } catch (error) {
    next.summary = `回滚中断：${error.message}。请核对当前状态和保护引用。`
    next.commands.push(...log)
    await onRecord(next)
    throw error
  }
  next.commands.push(...log)
  return next
}

module.exports = { guardIgnoredFiles, initialBranchHeads, protectWorktree, readRef, recordOutcome, recoveryRecord, restoreWorktree, rollback }
