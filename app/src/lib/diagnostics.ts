export const diagnosticExamples = [
  { id: 'diag-push', title: '推送被拒绝', context: '执行“同步个人功能分支”后', text: '! [rejected] feature/pay -> feature/pay (non-fast-forward)\nerror: failed to push some refs to origin\nhint: Updates were rejected because the tip of your current branch is behind its remote counterpart.' },
  { id: 'diag-conflict', title: '变基发生冲突', context: '重放第 2 个本地提交时', text: 'Applying: feat: update payment flow\nCONFLICT (content): Merge conflict in src/payment.ts\nerror: could not apply 72ac19d... feat: update payment flow' },
  { id: 'diag-auth', title: '私有仓库认证失败', context: '克隆授权远程仓库时', text: 'remote: Invalid username or token. Password authentication is not supported for Git operations.\nfatal: Authentication failed for https://github.com/acme/private.git' },
  { id: 'diag-dirty', title: '切换分支被阻止', context: '存在未提交文件时', text: 'error: Your local changes to the following files would be overwritten by checkout:\n  src/components/GraphScene.tsx\nPlease commit your changes or stash them before you switch branches.' },
]
