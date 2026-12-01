const { execFile } = require('node:child_process')
const fs = require('node:fs/promises')
const path = require('node:path')
const { sanitizeText } = require('../shared/diagnostics.mjs')

const palette = ['#AAF7B3', '#C6A1CE', '#8AB2D1', '#FFC09A', '#8AC1A0', '#EFEDBD']
const unmergedCodes = new Set(['DD', 'AU', 'UD', 'UA', 'DU', 'AA', 'UU'])

function validateRemoteUrl(value) {
  const input = String(value ?? '').trim()
  if (/^[a-z0-9_.-]+@[a-z0-9.-]+:[^\s]+$/i.test(input) && !input.startsWith('-')) return input
  let url
  try { url = new URL(input) } catch { throw new Error('远程地址格式无效，请输入 HTTPS 或 SSH Git 地址。') }
  if (!['https:', 'ssh:'].includes(url.protocol) || !url.hostname || !url.pathname || url.pathname === '/') {
    throw new Error('请输入包含仓库路径的 HTTPS 或 SSH 地址。')
  }
  if (url.password || (url.protocol === 'https:' && url.username) || url.search || url.hash) {
    throw new Error('请使用不含密码、查询参数的仓库地址；访问令牌可单独填写。')
  }
  return input
}

function displayUrl(value) {
  return String(value ?? '').replace(/^(https?:\/\/)[^/\s]+@/i, '$1').replace(/^(https?:\/\/[^\s]*?)[?#].*$/i, '$1')
}

function gitEnvironment(auth) {
  const env = { ...process.env }
  for (const key of Object.keys(env)) {
    if (/^GIT_(DIR|WORK_TREE|COMMON_DIR|INDEX_FILE|PREFIX|OBJECT_DIRECTORY|ALTERNATE_OBJECT_DIRECTORIES|NAMESPACE|LITERAL_PATHSPECS|GLOB_PATHSPECS|NOGLOB_PATHSPECS|ICASE_PATHSPECS)$/i.test(key)) delete env[key]
  }
  Object.assign(env, { LC_ALL: 'C', GIT_TERMINAL_PROMPT: '0', GCM_INTERACTIVE: 'Never', GIT_EDITOR: 'true' })
  const secrets = []
  if (auth?.token && /^https:\/\//i.test(auth.url ?? '')) {
    const credentials = `${auth.username || 'oauth2'}:${auth.token}`
    const encoded = Buffer.from(credentials).toString('base64')
    const slot = /^\d{1,3}$/.test(env.GIT_CONFIG_COUNT) ? Number(env.GIT_CONFIG_COUNT) : 0
    env.GIT_CONFIG_COUNT = String(slot + 1)
    env[`GIT_CONFIG_KEY_${slot}`] = `http.${auth.url}.extraHeader`
    env[`GIT_CONFIG_VALUE_${slot}`] = `Authorization: Basic ${encoded}`
    secrets.push(credentials, encoded, auth.token)
  }
  return { env, secrets }
}

function gitAt(cwd, auth) {
  const { env, secrets } = gitEnvironment(auth)
  return (args, { indexFile, allow = [], maxBuffer = 16 * 1024 * 1024, timeout = 120_000 } = {}) =>
    new Promise((resolve, reject) => {
      const child = execFile('git', ['-c', 'submodule.recurse=false', '-c', 'core.quotePath=false', ...args], {
        cwd, env: indexFile ? { ...env, GIT_INDEX_FILE: indexFile } : env, windowsHide: true, encoding: 'utf8', maxBuffer, timeout,
      }, (error, stdout, stderr) => {
        if (!error || allow.includes(error.code)) return resolve(stdout)
        const message = error.code === 'ENOENT' ? '找不到 Git 或工作目录，请检查 Git 安装与仓库路径。'
          : error.killed ? 'Git 操作超时。请刷新仓库，核对已经完成的步骤。'
            : stderr.trim() || stdout.trim() || error.message
        reject(Object.assign(new Error(sanitizeText(message, secrets)), { code: error.code }))
      })
      child.stdin.on('error', () => {})
      child.stdin.end()
    })
}

async function findRepository(cwd) {
  if (typeof cwd !== 'string' || !cwd.trim()) throw new Error('请选择本地仓库目录。')
  const directory = await fs.realpath(path.resolve(cwd.trim()))
  const root = (await gitAt(directory)(['rev-parse', '--show-toplevel'])).replace(/\r?\n$/, '')
  const canonical = await fs.realpath(root)
  const git = gitAt(canonical)
  const gitDir = (await git(['rev-parse', '--absolute-git-dir'])).replace(/\r?\n$/, '')
  const commonDir = await fs.realpath((await git(['rev-parse', '--path-format=absolute', '--git-common-dir'])).replace(/\r?\n$/, ''))
  return { cwd: canonical, gitDir, commonDir, git }
}

function parseStatus(raw) {
  const state = { head: '', currentBranch: '', detached: false, tracking: '', ahead: 0, behind: 0, files: [] }
  const entries = raw.split('\0')
  for (let i = 0; i < entries.length; i += 1) {
    const entry = entries[i]
    if (entry.startsWith('# branch.')) {
      const [key, value] = [entry.slice(9, entry.indexOf(' ', 9)), entry.slice(entry.indexOf(' ', 9) + 1)]
      if (key === 'oid' && value !== '(initial)') state.head = value
      if (key === 'head') {
        state.detached = value === '(detached)'
        state.currentBranch = state.detached ? 'HEAD' : value
      }
      if (key === 'upstream') state.tracking = value
      if (key === 'ab') [state.ahead, state.behind] = value.split(' ').map((count) => Math.abs(Number(count)))
    } else if (entry.startsWith('? ')) {
      state.files.push({ path: entry.slice(2), index: '?', workingDir: '?' })
    } else if (/^[12u] /.test(entry)) {
      const fields = entry.split(' ')
      const type = fields[0]
      const file = {
        path: fields.slice(type === '1' ? 8 : type === '2' ? 9 : 10).join(' '),
        index: fields[1][0].replace('.', ' '),
        workingDir: fields[1][1].replace('.', ' '),
      }
      if (type === '2') file.originalPath = entries[++i]
      if (/^S.(M.|.U)$/.test(fields[2])) file.dirtySubmodule = true
      state.files.push(file)
    }
  }
  return state
}

async function currentOperation(gitDir) {
  const entries = new Set(await fs.readdir(gitDir))
  if (entries.has('rebase-merge')) return 'rebase'
  if (entries.has('rebase-apply')) {
    const apply = await fs.readdir(path.join(gitDir, 'rebase-apply')).catch(() => [])
    return apply.includes('applying') ? 'am' : 'rebase'
  }
  if (entries.has('MERGE_HEAD')) return 'merge'
  if (entries.has('REVERT_HEAD')) return 'revert'
  if (entries.has('CHERRY_PICK_HEAD')) return 'cherry-pick'
  if (entries.has('sequencer')) {
    const todo = await fs.readFile(path.join(gitDir, 'sequencer', 'todo'), 'utf8').catch(() => '')
    if (/^revert /m.test(todo)) return 'revert'
    if (/^pick /m.test(todo)) return 'cherry-pick'
  }
  return null
}

async function readState(repo) {
  const [raw, operationInProgress] = await Promise.all([
    repo.git(['--no-optional-locks', 'status', '--porcelain=v2', '-z', '--branch', '--untracked-files=all', '--ignore-submodules=none']),
    currentOperation(repo.gitDir),
  ])
  return { ...parseStatus(raw), operationInProgress }
}

async function readRefs(git) {
  const raw = await git(['for-each-ref', '--format=%(refname)%00%(objectname)%00%(*objectname)%00%(symref)%00%(upstream:remotename)%00%(upstream:remoteref)%00%(upstream)',
    'refs/heads', 'refs/remotes', 'refs/tags'])
  return new Map(raw.split(/\r?\n/).filter(Boolean).map((line) => {
    const [ref, hash, peeled, symbolic, remote, upstreamRef, trackingRef] = line.split('\0')
    return [ref, { hash, peeled, symbolic, remote, upstreamRef, trackingRef }]
  }))
}

function upstreamFor(state, refs) {
  const branch = state.detached ? undefined : refs.get(`refs/heads/${state.currentBranch}`)
  return branch?.upstreamRef ? { remote: branch.remote, ref: branch.upstreamRef, head: refs.get(branch.trackingRef)?.hash ?? '' } : undefined
}

function layoutCommits(commits) {
  const lanes = []
  const visible = new Set(commits.map((commit) => commit.hash))
  function nextLane() {
    const vacant = lanes.indexOf(null)
    return vacant === -1 ? lanes.length : vacant
  }
  for (const commit of commits) {
    const assigned = lanes.indexOf(commit.hash)
    const lane = assigned === -1 ? nextLane() : assigned
    commit.lane = lane
    commit.color = palette[lane % palette.length]
    lanes[lane] = null
    for (const parent of commit.parents) {
      if (visible.has(parent) && !lanes.includes(parent)) lanes[lanes[lane] === null ? lane : nextLane()] = parent
    }
  }
  return commits
}

async function readSnapshot(repo, state, refs) {
  state ??= await readState(repo)
  refs ??= await readRefs(repo.git)
  const git = repo.git
  const [remoteNames, log] = await Promise.all([
    git(['remote']),
    git(['log', '--topo-order', '-n', '60', '-z', '--encoding=UTF-8', '--format=%H%x00%h%x00%P%x00%an%x00%aI%x00%s',
      '--branches', '--remotes', '--tags', ...(state.head ? ['HEAD'] : []), '--']),
  ])
  const remotes = await Promise.all(remoteNames.split(/\r?\n/).filter(Boolean).map(async (name) => ({
    name, url: displayUrl((await git(['remote', 'get-url', '--', name], { allow: [2, 128] })).trimEnd()),
  })))
  const branches = []
  const labels = new Map()
  function addLabel(hash, label) {
    if (!labels.has(hash)) labels.set(hash, [])
    labels.get(hash).push(label)
  }
  if (state.head) addLabel(state.head, 'HEAD')
  for (const [ref, entry] of refs) {
    const [, kind, ...parts] = ref.split('/')
    const name = parts.join('/')
    if (entry.symbolic) continue
    if (kind !== 'tags') branches.push({
      name, remote: kind === 'remotes', current: !state.detached && kind === 'heads' && name === state.currentBranch,
      upstream: kind === 'heads' ? upstreamFor({ currentBranch: name }, refs) : undefined,
    })
    addLabel(entry.peeled || entry.hash, name)
  }
  if (!state.head && state.currentBranch) branches.unshift({ name: state.currentBranch, remote: false, current: true })
  const commits = []
  const fields = log.split('\0')
  for (let i = 0; i + 5 < fields.length; i += 6) {
    const [hash, shortHash, parents, author, date, message] = fields.slice(i, i + 6)
    commits.push({ hash, shortHash, parents: parents ? parents.split(' ') : [], author, date, message, refs: labels.get(hash) || [] })
  }
  const upstream = upstreamFor(state, refs)
  const defaultRemote = upstream?.remote && upstream.remote !== '.' ? upstream.remote
    : remotes.some((remote) => remote.name === 'origin') ? 'origin' : remotes.length === 1 ? remotes[0].name : ''
  const remoteDefault = refs.get(`refs/remotes/${defaultRemote}/HEAD`)?.symbolic
  const defaultBranch = remoteDefault?.startsWith(`refs/remotes/${defaultRemote}/`) && remoteDefault.slice(`refs/remotes/${defaultRemote}/`.length)
    || ['main', 'master', 'trunk'].find((name) => refs.has(`refs/heads/${name}`) || refs.has(`refs/remotes/${defaultRemote}/${name}`))
    || (state.detached ? branches.find((branch) => !branch.remote)?.name : state.currentBranch) || ''
  return { ...state, name: path.basename(repo.cwd), path: repo.cwd, commits: layoutCommits(commits), branches, remotes, upstream, defaultRemote,
    defaultBranch, hasConflicts: hasConflicts(state), isDemo: false }
}

function hasConflicts(state) {
  return state.files.some((file) => unmergedCodes.has(file.index + file.workingDir))
}

function sameCheckout(left, right) {
  return left.head === right.head && left.currentBranch === right.currentBranch &&
    Boolean(left.detached) === Boolean(right.detached)
}

function requireCheckout(state, expected) {
  if (expected && !sameCheckout(state, expected)) throw new Error('仓库分支或 HEAD 已变化。请刷新快照并重新核对操作。')
}

module.exports = { findRepository, gitAt, hasConflicts, readRefs, readSnapshot, readState, requireCheckout, sameCheckout, upstreamFor, validateRemoteUrl }
