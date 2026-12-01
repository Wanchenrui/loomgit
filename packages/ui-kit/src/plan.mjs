export const MAX_PLAN_STEPS = 12

const operations = {
  fetch: { risk: 'safe', fields: ['remote'] },
  pull: { risk: 'caution', changesWorktree: true, clean: true, fields: [] },
  push: { risk: 'caution', fields: ['remote', 'forceWithLease'] },
  commit: { risk: 'safe', changesWorktree: true, fields: ['message', 'stagedOnly','amend','signoff','changeId','gpgSign','basketId'] },
  branch: { risk: 'safe', changesWorktree: true, fields: ['branch'] },
  switch: { risk: 'caution', changesWorktree: true, fields: ['branch'] },
  merge: { risk: 'caution', changesWorktree: true, clean: true, fields: ['target'] },
  rebase: { risk: 'danger', changesWorktree: true, clean: true, fields: ['target'] },
  'cherry-pick': { risk: 'caution', changesWorktree: true, clean: true, fields: ['target', 'mainline'] },
  stash: { risk: 'safe', changesWorktree: true, fields: ['message'] },
  'stash-pop': { risk: 'caution', changesWorktree: true, fields: [] },
  'reset-soft': { risk: 'danger', changesWorktree: true, fields: ['target'] },
  'reset-hard': { risk: 'danger', changesWorktree: true, clean: true, fields: ['target'] },
  revert: { risk: 'caution', changesWorktree: true, clean: true, fields: ['target', 'mainline'] },
  recovery: { risk: 'safe', fields: ['branch', 'target'] },
  reflog: { risk: 'safe', fields: [] },
}

export function operationPolicy(operation) {
  return Object.hasOwn(operations, operation) ? operations[operation] : undefined
}

export function stepRisk(step) {
  return (step.operation === 'push' && step.params?.forceWithLease === true || step.operation === 'commit' && step.params?.amend === true)
    ? 'danger'
    : operationPolicy(step.operation)?.risk ?? 'caution'
}

export function planRisk(steps) {
  if (steps.some((step) => stepRisk(step) === 'danger')) return 'danger'
  return steps.some((step) => stepRisk(step) === 'caution') ? 'caution' : 'safe'
}

function hasControl(value) {
  return Array.from(value).some((character) => character.charCodeAt(0) < 32 || character.charCodeAt(0) === 127)
}

function validRef(value) {
  return value && value.length <= 240 && value !== '@' && !value.startsWith('-') && !value.includes('..') &&
    !value.includes('@{') && !/[\s~^:?*\\[\]]/.test(value) && !hasControl(value) &&
    value.split('/').every((part) => part && !part.startsWith('.') &&
      !part.endsWith('.') && !part.endsWith('.lock'))
}

function validateParameter(field, value, operation) {
  if (field === 'basketId') return value === undefined || value === '' || typeof value === 'string' && validRef(value)
  if (['forceWithLease','stagedOnly','signoff','changeId','gpgSign','amend'].includes(field)) return value === undefined || typeof value === 'boolean'
  if (field === 'mainline') return value === undefined || value === '' || (Number.isInteger(value) && value > 0 && value <= 32)
  if (field === 'remote' && (value === undefined || value === '')) return true
  if (typeof value !== 'string') return false
  if (field === 'message') return value.trim().length > 0 && Array.from(value).length <= (operation === 'commit' ? 16000 : 180) && !hasControl(operation === 'commit' ? value.replaceAll('\n','') : value)
  if (field === 'target') return validRef(value) || /^HEAD(?:~\d{1,8}|@\{\d{1,8}\})$/.test(value)
  return validRef(value) && (operation !== 'branch' && operation !== 'recovery' || value !== 'HEAD')
}

const fieldLabels = { remote: '远程', branch: '分支名称', target: '目标引用', message: '说明', mainline: '主线父提交' }

export function validatePlan(steps) {
  if (!Array.isArray(steps) || steps.length < 1 || steps.length > MAX_PLAN_STEPS) {
    return `操作组合需要包含 1–${MAX_PLAN_STEPS} 个步骤。`
  }
  for (const [index, step] of steps.entries()) {
    const policy = step && typeof step.operation === 'string' && operationPolicy(step.operation)
    if (!policy) return `第 ${index + 1} 步使用了未知操作。`
    for (const field of policy.fields) {
      if (!validateParameter(field, step.params?.[field], step.operation)) {
        return `请检查第 ${index + 1} 步的${fieldLabels[field] || '参数'}。`
      }
    }
    if (step.operation === 'pull' && step.params?.skipWithoutUpstream !== undefined &&
      typeof step.params.skipWithoutUpstream !== 'boolean') {
      return `请检查第 ${index + 1} 步的上游设置。`
    }
  }
  return ''
}

export function stepCommands(step, context = {}) {
  const params = step.params ?? {}
  const remote = context.remote || params.remote || '<上游或默认远程>'
  const branch = params.branch || '<分支>'
  const target = params.target || '<提交或引用>'
  const mainline = params.mainline ? ['-m', String(params.mainline)] : []
  switch (step.operation) {
    case 'fetch': return [['fetch', '--prune', remote]]
    case 'pull': return [
      ['fetch', '--no-tags', remote, context.pullRef || 'refs/heads/<上游分支>'],
      ['merge', '--ff-only', '--no-edit', '--no-autostash', '--no-overwrite-ignore', 'FETCH_HEAD'],
    ]
    case 'push': {
      const ref = context.pushRef || 'refs/heads/<目标分支>'
      const args = ['push']
      if (params.forceWithLease) args.push(`--force-with-lease=${ref}:${context.lease || '<已核对的远程提交>'}`)
      else if (context.setUpstream !== false) args.push('--set-upstream')
      return [[...args, remote, `HEAD:${ref}`]]
    }
    case 'commit': {
      const commit = ['commit', ...(params.amend ? ['--amend'] : []), ...(params.signoff ? ['--signoff'] : []), ...(params.gpgSign ? ['-S'] : []), '-m', params.message?.trim() || '<提交说明>']
      return params.stagedOnly ? [commit] : [['add', '-A'], commit]
    }
    case 'branch': return [['switch', '--no-overwrite-ignore', '-c', branch]]
    case 'switch': return [['switch', '--no-overwrite-ignore', branch]]
    case 'merge': return [['merge', '--no-edit', '--no-autostash', '--no-overwrite-ignore', target]]
    case 'rebase': return [['rebase', '--no-autostash', target]]
    case 'cherry-pick': return [['cherry-pick', ...mainline, target]]
    case 'stash': return [['stash', 'push', '--include-untracked', '-m', params.message?.trim() || '<暂存说明>']]
    case 'stash-pop': return [['stash', 'pop', '--index']]
    case 'reset-soft': return [['reset', '--soft', target, '--']]
    case 'reset-hard': return [['reset', '--hard', target, '--']]
    case 'revert': return [['revert', '--no-edit', ...mainline, target]]
    case 'recovery': return [['branch', branch, target]]
    case 'reflog': return [['reflog', 'show', '-n', '30', '--date=relative']]
    default: throw new Error('未知 Git 操作。')
  }
}

export function formatCommand(args) {
  return ['git', ...args.map((arg) => /^[\w./@:+={}<>~/-]+$/.test(arg) ? arg : JSON.stringify(arg))].join(' ')
}

export function previewStep(step, context) {
  const commands = stepCommands(step, context).map(formatCommand).join(' && ')
  return step.operation === 'pull' && step.params?.skipWithoutUpstream ? `${commands}（已有上游时）` : commands
}
