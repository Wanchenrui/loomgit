export function sanitizeText(input, secrets = []) {
  let text = String(input ?? '')
  for (const secret of [...new Set(secrets.filter(Boolean))].sort((a, b) => b.length - a.length)) {
    text = text.split(secret).join('<redacted>').split(encodeURIComponent(secret)).join('<redacted>')
  }
  return text
    .replace(/((?:https?|ssh):\/\/)[^\s/@]+@/gi, '$1<redacted>@')
    .replace(/((?:https?|ssh):\/\/[^\s?#]+)[?#][^\s'"]+/gi, '$1?<redacted>')
    .replace(/(authorization:\s*(?:basic|bearer)\s+)[a-z0-9+/=._~-]+/gi, '$1<redacted>')
    .replace(/\b(?:gh[pousr]_[a-z0-9_]{20,}|github_pat_[a-z0-9_]{20,}|glpat-[a-z0-9_-]{16,})\b/gi, '<redacted>')
    .trim().slice(0, 2400)
}

const rules = [
  {
    pattern: /authentication failed|permission denied \(publickey\)|could not read username|returned error: (?:401|403)|invalid username or token/i,
    code: 'AUTH_FAILED', title: '远程认证没有通过',
    summary: '远程拒绝了当前凭据。检查执行记录，确认组合中已经完成的本地步骤。',
    causes: ['令牌已过期或缺少仓库权限', 'SSH 密钥或单点登录授权尚未配置'],
    suggestions: [{ label: '核对远程访问', detail: '检查仓库权限、系统凭据管理器和 SSH 设置。' }],
  },
  {
    pattern: /non-fast-forward|fetch first|stale info|not possible to fast-forward|divergent branches/i,
    code: 'REMOTE_DIVERGED', title: '分支无法快进或租约已变化',
    summary: '先获取远程提交并比较差异，再选择合并、变基或更新租约。',
    causes: ['远程分支新增了本地没有的提交', '本地和上游历史已分叉', '远程提交已离开核对时的租约位置'],
    suggestions: [
      { label: '获取远程引用', detail: '更新远程跟踪分支，再检查提交图。', operation: 'fetch' },
      { label: '核对合并目标', detail: '为共享分支准备合并组合。', operation: 'merge' },
    ],
  },
  {
    pattern: /\bconflict\b|automatic merge failed|could not apply|unmerged|未合并文件|进行中的操作/i,
    code: 'MERGE_CONFLICT', title: '仓库有等待处理的冲突或操作',
    summary: 'Git 已停在当前状态。查看变更文件和恢复记录，再处理冲突或恢复执行前状态。',
    causes: ['同一文件的改动无法自动整合', '先前的合并、变基或摘取尚未完成'],
    suggestions: [{ label: '核对恢复记录', detail: '如果本次操作由织仓启动，可从对应记录尝试回滚。' }],
  },
  {
    pattern: /local changes|would be overwritten|unstaged changes|被 Git 忽略的路径|子模块有未提交/i,
    code: 'DIRTY_WORKTREE', title: '当前改动挡住了 Git 操作',
    summary: '核对 Git 输出列出的文件，再决定提交、暂存或移走相关文件。',
    causes: ['目标版本会覆盖本地文件', '父仓库的保护快照无法保存子模块内部改动'],
    suggestions: [{ label: '核对后暂存工作现场', detail: '暂存当前仓库的已跟踪和未跟踪改动。', operation: 'stash' }],
  },
  {
    pattern: /nothing to commit|no changes added to commit/i,
    code: 'EMPTY_COMMIT', title: '当前没有可提交的差异',
    summary: '所选提交范围为空。返回工作台检查暂存区与工作区。',
    causes: ['没有暂存文件', '所选文件与当前提交内容相同'],
    suggestions: [],
  },
  {
    pattern: /not a git repository|does not appear to be a git repository|must be run in a work tree/i,
    code: 'NOT_REPOSITORY', title: '所选目录没有 Git 工作区',
    summary: '请选择带工作区的 Git 仓库目录或其中的子目录。',
    causes: ['选中了仓库外的目录或裸仓库'],
    suggestions: [],
  },
  {
    pattern: /could not resolve host|connection timed out|network is unreachable|ssl certificate|connection reset|操作超时/i,
    code: 'NETWORK_FAILURE', title: 'Git 连接失败或操作超时',
    summary: '检查网络、代理和证书，并刷新仓库确认操作进度。',
    causes: ['远程不可达或证书校验失败', 'Git 子进程在时限内未结束'],
    suggestions: [],
  },
  {
    pattern: /detached head|not currently on a branch|推送需要当前检出分支/i,
    code: 'DETACHED_HEAD', title: '推送需要检出本地分支',
    summary: '切换到已有分支，或从当前提交建立分支后再发布。',
    causes: ['当前检出的是提交、标签或远程跟踪引用'],
    suggestions: [{ label: '创建分支', detail: '保留当前提交并切换到新分支。', operation: 'branch' }],
  },
  {
    pattern: /please tell me who you are|author identity unknown|committer identity unknown/i,
    code: 'MISSING_IDENTITY', title: 'Git 缺少提交者身份',
    summary: '在仓库中设置 Git 的 user.name 和 user.email，再重试。',
    causes: ['当前 Git 环境没有可用的提交者姓名或邮箱'],
    suggestions: [],
  },
]

export function diagnoseGitError(input) {
  const evidence = sanitizeText(input) || 'Git 未提供错误详情。'
  const rule = rules.find(({ pattern }) => pattern.test(evidence))
  if (rule) {
    const { code, title, summary, causes, suggestions } = rule
    return { code, title, summary, causes, suggestions, evidence }
  }
  return {
    code: 'GIT_OPERATION_FAILED', title: 'Git 操作未完成',
    summary: evidence.split(/\r?\n/)[0],
    causes: [], suggestions: [], evidence,
  }
}
