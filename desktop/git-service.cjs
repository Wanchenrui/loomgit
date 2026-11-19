const fs = require('node:fs/promises')
const path = require('node:path')
const { formatCommand, operationPolicy, stepCommands, validatePlan } = require('../shared/plan.mjs')
const { diagnoseGitError, sanitizeText } = require('../shared/diagnostics.mjs')
const { findRepository, gitAt, hasConflicts, readRefs, readSnapshot, readState, requireCheckout, upstreamFor, validateRemoteUrl } = require('./git-repository.cjs')
const { guardIgnoredFiles, initialBranchHeads, protectWorktree, readRef, recordOutcome, recoveryRecord, restoreWorktree, rollback } = require('./recovery.cjs')

const logFormat = '--format=%H%x00%h%x00%gs%x00%gD'
const diffFlags = ['--no-ext-diff', '--no-textconv', '--no-color', '--src-prefix=a/', '--dst-prefix=b/', '--output-indicator-new=+', '--output-indicator-old=-', '--output-indicator-context= ']
const fail = (error, details) => {
  const diagnosis = diagnoseGitError(error?.message || error)
  return { ok: false, message: diagnosis.title, diagnosis, ...details }
}

async function selectedFile(repo, filePath) {
  const state = await readState(repo)
  const file = state.files.find((entry) => entry.path === filePath)
  if (!file) throw new Error('这个文件已不在变更列表中，请刷新快照。')
  return { state, file, paths: [...new Set([file.path, file.originalPath].filter(Boolean))] }
}

function diffResult(text, expanded) {
  const limit = expanded ? 1_000_000 : 100_000
  return { text: text.slice(0, limit), truncated: text.length > limit }
}

// With --raw --numstat -z, Git writes file pairs followed by line counts.
function commitFiles(raw) {
  const fields = raw.split('\0')
  const files = []
  let i = 0
  while (fields[i]?.startsWith(':')) {
    const status = fields[i++].split(' ').at(-1)[0]
    const firstPath = fields[i++]
    const renamed = status === 'R' || status === 'C'
    files.push({ status, path: renamed ? fields[i++] : firstPath, originalPath: renamed ? firstPath : undefined })
  }
  const byPath = new Map(files.map((file) => [file.path, file]))
  while (fields[i]) {
    const match = /^(\d+|-)\t(\d+|-)\t([\s\S]*)$/.exec(fields[i++])
    if (!match) throw new Error('无法解析提交文件统计。')
    let name = match[3]
    if (!name) { i++; name = fields[i++] }
    const file = byPath.get(name)
    if (file) {
      file.added = match[1] === '-' ? null : Number(match[1])
      file.removed = match[2] === '-' ? null : Number(match[2])
    }
  }
  return files
}

async function inspectDiff(repo, request) {
  const git = repo.git
  const diff = { allow: ['ERR_CHILD_PROCESS_STDIO_MAXBUFFER'] }
  if (request?.kind === 'commit' || request?.kind === 'commit-files') {
    if (!/^(?:[a-f0-9]{40}|[a-f0-9]{64})$/i.test(request.hash)) throw new Error('提交哈希无效。')
    const show = ['show', '--format=', '--root', '--diff-merges=first-parent', '--find-renames', ...diffFlags]
    if (request.kind === 'commit-files') {
      const raw = await git([...show, '--raw', '--numstat', '-z', request.hash, '--'])
      return { files: commitFiles(raw) }
    }
    // A path can be a file on one side and a directory on the other.
    const paths = [request.originalPath, request.path].filter(Boolean).flatMap(name => [
      ':(top,literal)' + name, ':(exclude,top,glob)' + name.replace(/[[\]*?\\]/g, char => '\\' + char) + '/**',
    ])
    return diffResult(await git([...show, '--patch', request.hash, '--', ...paths], diff), request.expanded)
  }
  if (!['staged', 'worktree'].includes(request?.kind)) throw new Error('请选择要查看的差异范围。')
  const { file, paths } = await selectedFile(repo, request.path)
  if (file.index === '?') {
    if (request.kind === 'staged') return diffResult('')
    return diffResult(await git(['diff', '--no-index', ...diffFlags, '--', '/dev/null', `./${file.path}`], { allow: [1, ...diff.allow] }), request.expanded)
  }
  return diffResult(await git(['--literal-pathspecs', 'diff', ...diffFlags, ...(request.kind === 'staged' ? ['--cached'] : []), '--', ...paths], diff), request.expanded)
}

async function readReflog(repo) {
  const state = await readState(repo)
  if (!state.head) return []
  const raw = await repo.git(['reflog', 'show', '-z', '-n', '30', logFormat])
  const fields = raw.split('\0')
  const entries = []
  for (let index = 0; index + 3 < fields.length; index += 4) {
    const [hash, shortHash, summary, selector] = fields.slice(index, index + 4)
    entries.push({ hash, shortHash, summary: sanitizeText(summary), selector })
  }
  return entries
}

function createGitService({ onProgress = () => {}, onRecord = async () => {}, lookupAuth = async () => undefined } = {}) {
  const active = new Set()

  async function withRepository(cwd, handler) {
    const repo = await findRepository(cwd)
    if (active.has(repo.commonDir)) throw new Error('该仓库正在执行另一项操作，请等待完成。')
    active.add(repo.commonDir)
    try { return await handler(repo) } finally { active.delete(repo.commonDir) }
  }

  async function networkGit(repo, remote, push = false) {
    const url = (await repo.git(['remote', 'get-url', ...(push ? ['--push'] : []), '--', remote])).trimEnd()
    const auth = await lookupAuth(repo.cwd, url)
    return auth?.token ? gitAt(repo.cwd, { ...auth, url }) : repo.git
  }

  async function credentialUrl(cwd, remote) {
    return withRepository(cwd, async (repo) => {
      const urls = await Promise.all([[], ['--push']].map((args) => repo.git(['remote', 'get-url', ...args, '--', remote])))
      const [fetch, push] = urls.map((url) => validateRemoteUrl(url.trimEnd()))
      if (fetch !== push) throw new Error('此远程配置了不同的获取和推送地址。请在 Git 凭据管理器中分别配置。')
      if (!/^https:\/\//i.test(fetch)) throw new Error('此功能用于 HTTPS 远程。')
      return fetch
    })
  }

  function preferredRemote(state, refs, names) {
    const upstream = upstreamFor(state, refs)?.remote
    if (names.includes(upstream)) return upstream
    return names.includes('origin') ? 'origin' : names.length === 1 ? names[0] : ''
  }

  async function prepareStep(repo, step, state, refs, names, reviewedLease) {
    const operation = step.operation
    const params = step.params ?? {}
    const context = {}
    let git = repo.git
    if (operation === 'fetch' || operation === 'push') {
      context.remote = params.remote || preferredRemote(state, refs, names)
      if (!context.remote || !names.includes(context.remote) || context.remote.startsWith('-')) throw new Error('请选择仓库中已配置的远程。')
      if (operation === 'push') {
        if (state.detached) throw new Error('推送需要当前检出分支。')
        if (!state.head) throw new Error('请先创建首个提交，再推送分支。')
        const upstream = upstreamFor(state, refs)
        context.setUpstream = !upstream
        context.pushRef = upstream?.remote === context.remote ? upstream.ref : `refs/heads/${state.currentBranch}`
        if (!context.pushRef.startsWith('refs/heads/')) throw new Error('推送目标需要是远程分支。')
        if (params.forceWithLease) {
          if (upstream?.remote !== context.remote || !reviewedLease ||
            reviewedLease.remote !== context.remote || reviewedLease.ref !== context.pushRef ||
            !/^(?:[a-f0-9]{40}|[a-f0-9]{64})$/i.test(reviewedLease.head)) {
            throw new Error('带租约推送需要已核对的上游分支和远程提交。请先获取远程引用，再重新核对。')
          }
          context.lease = reviewedLease.head
        }
      }
      git = await networkGit(repo, context.remote, operation === 'push')
    }
    if (operation === 'pull') {
      const upstream = upstreamFor(state, refs)
      if (!upstream) {
        if (params.skipWithoutUpstream) return { commands: [], skip: '当前分支尚未设置上游，跳过快进同步。' }
        throw new Error('当前分支尚未设置上游。首次发布分支时请先推送。')
      }
      context.remote = upstream.remote
      context.pullRef = upstream.ref
      if (context.remote !== '.' && (!names.includes(context.remote) || context.remote.startsWith('-'))) throw new Error('上游远程已不可用。')
      git = context.remote === '.' ? repo.git : await networkGit(repo, context.remote)
    }
    if (operation === 'reflog' && !state.head) return { commands: [], skip: '仓库还没有 HEAD 引用日志。' }
    if (operation === 'stash-pop' && !await readRef(repo.git, 'refs/stash')) throw new Error('没有可恢复的暂存。')
    if (['merge', 'rebase', 'cherry-pick', 'reset-soft', 'reset-hard', 'revert', 'recovery'].includes(operation)) {
      const target = await readRef(repo.git, `${params.target}^{commit}`)
      if (!target) throw new Error(`找不到目标提交或引用：${params.target}`)
      if (operation === 'reset-hard' || operation === 'rebase') await guardIgnoredFiles(repo.git, target)
      if (operation === 'revert' || operation === 'cherry-pick') {
        const parents = (await repo.git(['show', '-s', '--format=%P', target, '--'])).trim().split(' ').filter(Boolean)
        if (parents.length > 1 && !params.mainline) throw new Error('目标是合并提交，请指定主线父提交序号。')
        if (params.mainline && params.mainline > parents.length) throw new Error(`目标提交只有 ${parents.length} 个父提交，请检查主线序号。`)
      }
    }
    return { git, commands: stepCommands(step, context) }
  }

  async function execute(repo, title, steps, confirmations, expected) {
    const validation = validatePlan(steps)
    if (validation) throw new Error(validation)
    if (steps.some((step) => ['rebase', 'reset-soft'].includes(step.operation) || step.params?.forceWithLease === true && step.operation === 'push') &&
      confirmations.rewrite !== true) throw new Error('改写历史需要重新核对并确认。')
    if (steps.some((step) => step.operation === 'reset-hard') && confirmations.destructive !== true) {
      throw new Error('硬重置需要重新核对并确认。')
    }

    const git = repo.git
    const [before, initialRefs, rawNames] = await Promise.all([readState(repo), readRefs(git), git(['remote'])])
    requireCheckout(before, expected)
    const names = rawNames.split(/\r?\n/).filter(Boolean)
    const hasLocalMutation = steps.some((step) => operationPolicy(step.operation).changesWorktree)
    if (hasLocalMutation && (before.operationInProgress || hasConflicts(before))) throw new Error('仓库有进行中的操作或未合并文件，请先处理。')
    if (hasLocalMutation && before.files.some((file) => file.dirtySubmodule)) throw new Error('子模块有未提交改动，请先在子模块中处理。')
    const firstCommit = steps.findIndex((step) => step.operation === 'commit')
    const beforeCommit = firstCommit >= 0 ? steps.slice(0, firstCommit) : steps
    if (!before.head && beforeCommit.some((step) => !['branch', 'fetch', 'reflog'].includes(step.operation))) {
      throw new Error('仓库尚无首个提交，请先提交后再运行这项操作。')
    }
    const reviewedLease = expected ? expected.upstream : upstreamFor(before, initialRefs)
    const record = recoveryRecord(repo, before, sanitizeText(title || '操作组合').slice(0, 120))
    const logs = []
    const progress = (line) => onProgress(sanitizeText(line))
    const save = () => onRecord(structuredClone(record))
    let state = before
    let interrupted
    let entries
    let pendingChanges
    let started = false

    try {
      // Resolve the first step before writing any backup or moving user files.
      const first = await prepareStep(repo, steps[0], state, initialRefs, names, reviewedLease)
      started = true
      if (hasLocalMutation) {
        if (before.head) {
          const backup = `refs/loomgit/backup/${record.id}`
          record.branchHeads = await initialBranchHeads(git, before, initialRefs, steps)
          await git(['update-ref', backup, before.head])
          record.backupRef = backup
        }
        await recordOutcome(repo, record, before)
        await save()
      }
      const firstMutation = steps.findIndex((step) => operationPolicy(step.operation).changesWorktree)
      for (const [index, step] of steps.entries()) {
        const policy = operationPolicy(step.operation)
        const prepared = index === 0 ? first : await prepareStep(repo, step, state, await readRefs(git), names, reviewedLease)
        progress(`准备执行：${step.title || step.operation}`)
        if (prepared.skip) {
          if (step.operation === 'reflog') entries = []
          logs.push(prepared.skip)
          progress(prepared.skip)
          continue
        }
        const initialChanges = index === firstMutation && record.backupRef && state.files.length
        if (initialChanges || policy.clean && state.files.length) {
          const ref = initialChanges ? `refs/loomgit/worktree/${record.id}` : `refs/loomgit/step/${record.id}-${index + 1}`
          await protectWorktree(repo, state, ref, async (hash) => {
            pendingChanges = { ref, state }
            if (initialChanges) {
              record.stashRef = ref
              record.stashHash = hash
            } else record.protectedChanges.push(ref)
            await save()
            progress('已保存暂存区与工作区。')
          })
          if (!policy.clean) {
            await restoreWorktree(git, ref)
            pendingChanges = undefined
            record.stashRestored = true
          }
        }
        if (step.operation === 'stash-pop') {
          const ref = `refs/loomgit/stash/${record.id}-${index + 1}`
          await git(['update-ref', ref, 'refs/stash'])
          record.protectedChanges.push(ref)
          await save()
        }
        for (const command of prepared.commands) {
          const line = formatCommand(command)
          const network = command[0] === 'fetch' || command[0] === 'push'
          try { await (network ? prepared.git : git)(command, { timeout: network ? 300_000 : 120_000 }) }
          catch (error) { logs.push(`失败 · ${line}`); throw error }
          logs.push(line)
        }
        if (step.operation === 'reflog') entries = await readReflog(repo)
        if (policy.changesWorktree) {
          const next = await readState(repo)
          if (step.operation === 'commit' && next.head === state.head) throw new Error('nothing to commit, working tree clean')
          state = next
          if (hasConflicts(state) || state.operationInProgress) throw new Error('CONFLICT: Git 操作留下未合并文件。')
        }
        if (pendingChanges && step.operation !== 'reset-hard') {
          const { ref } = pendingChanges
          pendingChanges = undefined
          record.stashApplyAttempted = true
          await restoreWorktree(git, ref)
          if (ref === record.stashRef) record.stashRestored = true
          logs.push(`git stash apply --index ${ref}`)
          state = await readState(repo)
          progress('暂存区和工作区已恢复。')
        }
        pendingChanges = undefined
        record.commands = [...logs]
        if (hasLocalMutation) {
          await recordOutcome(repo, record, state)
          await save()
        }
        progress(`✓ ${logs.at(-1)}`)
      }
    } catch (error) {
      interrupted = error
      state = await readState(repo).catch(() => state)
      if (pendingChanges && !state.operationInProgress && !state.files.length && state.head === pendingChanges.state.head &&
        state.currentBranch === pendingChanges.state.currentBranch) {
        try {
          await restoreWorktree(git, pendingChanges.ref)
          if (pendingChanges.ref === record.stashRef) record.stashRestored = true
          logs.push(`git stash apply --index ${pendingChanges.ref}`)
        } catch (restoreError) {
          interrupted = new Error(`${error.message}\n恢复未提交改动时中断：${restoreError.message}`)
        }
      }
    }

    record.commands = logs.map((line) => sanitizeText(line))
    record.status = interrupted ? 'failed' : record.backupRef ? 'ready' : hasLocalMutation || steps.some((step) => step.operation === 'recovery') ? 'recorded' : 'remote'
    record.summary = interrupted ? `执行中断：${interrupted.message}` : record.backupRef ? '已保存执行前提交。' : '操作已完成。'
    if (record.stashRef) record.summary += ' 执行前的暂存区与工作区已保存。'
    let snapshot
    const warnings = []
    try { snapshot = await readSnapshot(repo) } catch (error) { warnings.push(`读取最新快照失败：${error.message}`) }
    const shouldRecord = started && (hasLocalMutation || logs.length > 0)
    if (shouldRecord) {
      try {
        if (hasLocalMutation) await recordOutcome(repo, record, snapshot ?? await readState(repo))
        await save()
      } catch (error) {
        warnings.push(`恢复记录写入失败：${sanitizeText(error.message)}。请保留界面显示的保护引用。`)
      }
    }
    const details = { snapshot, recovery: shouldRecord ? record : undefined, logs: record.commands, warning: warnings.join(' '), entries }
    return interrupted ? fail(interrupted, details) : { ok: true, message: record.summary, ...details }
  }

  return {
    validateRemoteUrl,
    credentialUrl,
    async cloneRepository(request) {
      try {
        const url = validateRemoteUrl(request?.url)
        if (typeof request.destination !== 'string' || !request.destination.trim()) throw new Error('请选择克隆目标目录。')
        const destination = path.resolve(request.destination.trim())
        if (destination === path.parse(destination).root) throw new Error('请选择有效的仓库目标目录。')
        const actualDestination = await fs.realpath(destination).catch((error) => {
          if (error.code !== 'ENOENT') throw error
          return destination
        })
        if (actualDestination === path.parse(actualDestination).root) throw new Error('请选择有效的仓库目标目录。')
        const key = process.platform === 'win32' ? actualDestination.toLowerCase() : actualDestination
        if (active.has(key)) throw new Error('该目录正在克隆。')
        active.add(key)
        try {
          const entries = await fs.readdir(actualDestination).catch((error) => { if (error.code !== 'ENOENT') throw error; return [] })
          if (entries.length) throw new Error('目标目录不为空，请选择一个空目录。')
          const git = gitAt(undefined, { url, username: request.username, token: request.token })
          onProgress('正在克隆仓库。')
          await git(['clone', '--', url, actualDestination], { timeout: 600_000 })
          try {
            return { ok: true, message: '远程仓库已克隆。', snapshot: await readSnapshot(await findRepository(actualDestination)) }
          } catch (error) {
            return { ok: true, message: '已克隆仓库。', warning: `快照读取失败：${sanitizeText(error.message)}` }
          }
        } finally { active.delete(key) }
      } catch (error) { return fail(error) }
    },
    async getSnapshot(cwd) { return readSnapshot(await findRepository(cwd)) },
    async openRepository(cwd) {
      try {
        return await withRepository(cwd, async (repo) => ({ ok: true, message: '仓库快照已更新。', snapshot: await readSnapshot(repo) }))
      } catch (error) { return fail(error) }
    },
    async executePlan(cwd, title, steps, confirmations = {}, expected) {
      try { return await withRepository(cwd, (repo) => execute(repo, title, steps, confirmations, expected)) }
      catch (error) { return fail(error) }
    },
    async rollback(cwd, record, expected) {
      try {
        return await withRepository(cwd, async (repo) => {
          let result
          try {
            const updated = await rollback(repo, record, expected, onRecord, onProgress)
            result = { ok: true, message: updated.summary, recovery: updated, logs: updated.commands }
            try { await onRecord(updated) } catch (error) { result.warning = `恢复记录写入失败：${sanitizeText(error.message)}` }
          } catch (error) { result = fail(error) }
          try { result.snapshot = await readSnapshot(repo) } catch (error) { result.warning ??= `读取最新快照失败：${sanitizeText(error.message)}` }
          return result
        })
      } catch (error) { return fail(error) }
    },
    async inspectDiff(cwd, request) {
      try {
        const repo = await findRepository(cwd)
        if (active.has(repo.commonDir)) throw new Error('该仓库正在执行另一项操作，请等待完成。')
        return { ok: true, ...await inspectDiff(repo, request) }
      }
      catch (error) { return fail(error) }
    },
    async readReflog(cwd) {
      try { return await withRepository(cwd, async (repo) => ({ ok: true, entries: await readReflog(repo) })) }
      catch (error) { return fail(error) }
    },
    async changeIndex(cwd, filePath, action, expected) {
      try {
        return await withRepository(cwd, async (repo) => {
          const { state, paths } = await selectedFile(repo, filePath)
          requireCheckout(state, expected)
          if (state.operationInProgress || hasConflicts(state)) throw new Error('仓库有进行中的操作或未合并文件，请先处理。')
          if (action === 'stage') await repo.git(['--literal-pathspecs', 'add', '-A', '--', filePath])
          else if (action === 'unstage') {
            if (state.head) await repo.git(['--literal-pathspecs', 'restore', '--staged', '--', ...paths])
            else await repo.git(['--literal-pathspecs', 'rm', '--cached', '--force', '--', ...paths])
          }
          else throw new Error('未知暂存操作。')
          return { ok: true, message: action === 'stage' ? '已暂存文件。' : '已取消暂存。', snapshot: await readSnapshot(repo) }
        })
      } catch (error) { return fail(error) }
    },
  }
}

module.exports = { createGitService, validateRemoteUrl }
