import type { OperationDefinition, OperationId, Recipe } from '@/types/git'

export const branchColors = {
  green: '#AAF7B3',
  blue: '#8AB2D1',
  orange: '#FFC09A',
  pink: '#C6A1CE',
  yellow: '#EFEDBD',
  teal: '#8AC1A0',
  primary: '#2474FF',
  red: '#FF7B72',
}

export const operations: OperationDefinition[] = [
  {
    id: 'fetch', label: '获取远程引用', english: 'Fetch', command: 'git fetch --prune <remote>', category: '同步',
    summary: '下载提交并更新远程跟踪引用。', mechanism: '将对象写入本地对象库，再更新所选远程的跟踪分支。',
    result: '远程跟踪分支前进，工作区不变', risk: 'safe', color: branchColors.blue,
    affects: ['对象库', '远程跟踪分支'],
  },
  {
    id: 'pull', label: '快进同步', english: 'Pull · FF only', command: 'git fetch <upstream> && git merge --ff-only FETCH_HEAD', category: '同步',
    summary: '仅在可以快进时整合上游，避免意外合并提交。', mechanism: '先获取上游，再把当前分支指针快进到上游；若双方已分叉则停止，而不是自动合并。',
    result: '落后的本地分支快进到上游，分叉时停止', risk: 'caution', color: branchColors.teal,
    affects: ['当前分支', '工作区', '暂存区'],
  },
  {
    id: 'push', label: '发布当前分支', english: 'Push', command: 'git push <remote> HEAD:<目标分支>', category: '同步',
    summary: '把本地提交发布到远程，并建立上游跟踪。', mechanism: '发送远程缺少的对象，再请求远程分支前进。普通 push 不会覆盖他人的新提交。',
    result: '远程分支新增本地提交', risk: 'caution', color: branchColors.orange,
    affects: ['远程分支', '上游配置'],
  },
  {
    id: 'commit', label: '创建提交', english: 'Commit', command: 'git commit -m "<提交说明>"', category: '提交',
    summary: '提交已暂存文件，或将全部变更暂存后提交。', mechanism: '用暂存区的内容创建本地提交。提交全部时先运行 git add -A。',
    result: '当前分支前进一个提交', risk: 'safe', color: branchColors.green,
    affects: ['对象库', 'HEAD', '当前分支'],
  },
  {
    id: 'branch', label: '创建功能分支', english: 'Branch', command: 'git switch -c feature/new-work', category: '分支',
    summary: '从当前提交开出独立工作线，并立即切换。', mechanism: '创建指向当前提交的新引用，然后把 HEAD 附加到新分支；已有提交不会被复制。',
    result: '出现新分支引用，HEAD 指向它', risk: 'safe', color: branchColors.pink,
    affects: ['分支引用', 'HEAD'],
  },
  {
    id: 'switch', label: '切换分支', english: 'Switch', command: 'git switch <branch>', category: '分支',
    summary: '移动 HEAD，并把工作区切换到目标分支。', mechanism: 'Git 根据目标提交更新工作区与暂存区；若本地改动会被覆盖，操作会被拒绝。',
    result: 'HEAD 与文件内容切换到另一分支', risk: 'caution', color: branchColors.yellow,
    affects: ['HEAD', '工作区', '暂存区'],
  },
  {
    id: 'merge', label: '合并分支', english: 'Merge', command: 'git merge --no-edit <branch>', category: '整合',
    summary: '保留两条历史，用合并提交连接它们。', mechanism: '寻找共同祖先并组合双方变化；发生分叉时创建一个拥有两个父提交的新节点。',
    result: '保留分支拓扑，新增合并提交', risk: 'caution', color: branchColors.orange,
    affects: ['当前分支', 'HEAD', '工作区'],
  },
  {
    id: 'rebase', label: '变基到上游', english: 'Rebase', command: 'git rebase origin/main', category: '整合',
    summary: '把当前分支的提交逐个重放到新基点上。', mechanism: '原提交保持内容但获得新哈希，旧节点由 reflog 保留。共享分支使用前必须确认协作边界。',
    result: '线性历史；当前分支提交被重写', risk: 'danger', color: branchColors.pink,
    affects: ['提交哈希', '当前分支', 'HEAD'],
  },
  {
    id: 'cherry-pick', label: '摘取提交', english: 'Cherry-pick', command: 'git cherry-pick <commit>', category: '整合',
    summary: '把某个提交的差异复制到当前分支。', mechanism: '取目标提交相对其父提交的变化，在当前 HEAD 上生成一个独立的新提交。',
    result: '当前分支新增同内容、不同哈希的提交', risk: 'caution', color: branchColors.yellow,
    affects: ['当前分支', 'HEAD', '工作区'],
  },
  {
    id: 'stash', label: '暂存工作现场', english: 'Stash', command: 'git stash push -u -m "LoomGit 暂存"', category: '提交',
    summary: '保存未提交改动（含未跟踪文件），恢复干净工作区。', mechanism: '把工作区和暂存区状态保存为 stash 提交，再将工作区恢复到 HEAD； stash 记录不会立即丢失。',
    result: '改动进入 stash 栈，工作区干净', risk: 'safe', color: branchColors.teal,
    affects: ['Stash 引用', '工作区', '暂存区'],
  },
  {
    id: 'stash-pop', label: '恢复最近暂存', english: 'Stash pop', command: 'git stash pop', category: '恢复',
    summary: '重新应用最近的 stash，成功后移除该条记录。', mechanism: '把 stash 中的差异应用回工作区；若有冲突，stash 会保留以便再次处理。',
    result: '未提交改动回到工作区', risk: 'caution', color: branchColors.blue,
    affects: ['Stash 引用', '工作区'],
  },
  {
    id: 'reset-soft', label: '软重置提交', english: 'Reset · soft', command: 'git reset --soft HEAD~1', category: '恢复',
    summary: '撤回本地提交，但保留全部改动并重新暂存。', mechanism: '只移动当前分支与 HEAD；工作区和暂存区内容不被覆盖，因此改动仍保留。',
    result: '提交离开分支顶端，改动保持暂存', risk: 'danger', color: branchColors.pink,
    affects: ['当前分支', 'HEAD'],
  },
  {
    id: 'reset-hard', label: '硬重置到恢复点', english: 'Reset · hard', command: 'git reset --hard <recovery>', category: '恢复',
    summary: '让分支、暂存区与工作区回到指定快照。', mechanism: '三个层级都对齐到目标提交。织仓先保存执行前提交和未提交现场。',
    result: '当前状态被恢复快照替代', risk: 'danger', color: branchColors.red,
    affects: ['当前分支', '工作区', '暂存区'],
  },
  {
    id: 'revert', label: '反向提交', english: 'Revert', command: 'git revert --no-edit <commit>', category: '恢复',
    summary: '新增一个反向提交，安全撤销已共享的变化。', mechanism: '计算目标提交的逆向补丁并创建新提交；原历史和提交哈希都保持不变。',
    result: '历史追加反向提交，适合共享分支', risk: 'caution', color: branchColors.green,
    affects: ['当前分支', 'HEAD', '工作区'],
  },
  {
    id: 'recovery', label: '创建恢复分支', english: 'Rescue branch', command: 'git branch loomgit/rescue <commit>', category: '恢复',
    summary: '给任意历史提交建立可见、可推送的引用。', mechanism: '新分支直接指向目标对象，不移动 HEAD，也不修改当前工作区。',
    result: '目标提交被恢复分支引用保护', risk: 'safe', color: branchColors.green,
    affects: ['分支引用'],
  },
  {
    id: 'reflog', label: '检查引用日志', english: 'Reflog', command: 'git reflog show --date=relative', category: '恢复',
    summary: '查看 HEAD 曾经指向的位置，寻找误操作前的节点。', mechanism: '读取本机引用移动记录。它属于当前克隆，不是远程共享历史，也不会自动永久保留。',
    result: '显示可恢复的历史 HEAD 位置', risk: 'safe', color: branchColors.blue,
    affects: ['只读'],
  },
]

export const operationMap = Object.fromEntries(operations.map((operation) => [operation.id, operation])) as Record<OperationId, OperationDefinition>

const step = (id: string, operation: OperationId, title: string, command: string, explanation: string, params?: Record<string, string | boolean | number>) => ({
  id, operation, title, command, explanation, ...(params ? { params } : {}),
})

export const recipes: Recipe[] = [
  {
    id: 'start-feature', title: '从最新主干开始新功能', need: '我要开始一个新需求', risk: 'caution', recommended: true,
    description: '先确认远程状态，再快进主干，最后建立独立分支。避免基于过期代码开发。',
    context: '适合功能开发、缺陷修复和独立实验。', outcome: '得到一个基于最新上游主干的新功能分支。', rollback: '恢复记录可返回起始分支，并保留新建分支。',
    steps: [
      step('start-1', 'fetch', '更新远程视图', 'git fetch origin --prune', '只读取远程变化，不碰工作区。'),
      step('start-2', 'switch', '回到集成分支', 'git switch main', '以主干作为新功能的起点。', { branch: 'main' }),
      step('start-3', 'pull', '快进主干', 'git pull --ff-only', '若历史已分叉会停止，不自动制造合并。'),
      step('start-4', 'branch', '创建并切换功能分支', 'git switch -c feature/new-work', '新分支从当前 HEAD 生长。', { branch: 'feature/new-work' }),
    ],
  },
  {
    id: 'sync-personal', title: '同步个人功能分支', need: '我的分支落后于主干', risk: 'danger', recommended: true,
    description: '先获取远程，再把个人提交重放到最新主干，最后使用带租约保护的推送。',
    context: '用于由你独占的功能分支。先获取并核对远程分支，再执行组合。', outcome: '功能分支基于最新主干，远程分支按已核对的租约更新。', rollback: '从恢复记录找回本地提交。远程分支变更需单独处理。',
    steps: [
      step('sync-1', 'fetch', '获取最新主干', 'git fetch origin --prune', '更新 origin/main，但不改本地文件。'),
      step('sync-2', 'rebase', '重放个人提交', 'git rebase origin/main', '提交会得到新哈希；冲突时可随时 abort。', { target: 'origin/main', rewrite: true }),
      step('sync-3', 'push', '安全更新远程分支', 'git push --force-with-lease origin HEAD', '租约检查可阻止覆盖他人的新提交。', { forceWithLease: true }),
    ],
  },
  {
    id: 'publish-work', title: '保存并发布一组改动', need: '我完成了改动，准备分享', risk: 'caution', recommended: true,
    description: '先提交本地改动。已有上游时只允许快进，再推送到远程。',
    context: '适合日常提交和首次发布功能分支。', outcome: '本地改动成为远程可评审的提交。', rollback: '未推送可软重置；已推送建议使用 revert。',
    steps: [
      step('publish-1', 'commit', '提交当前改动', 'git add -A && git commit -m "<提交说明>"', '创建本地提交。', { message: '' }),
      step('publish-2', 'pull', '整合上游变化', 'git pull --ff-only', '首次发布跳过此步，历史分叉时停止。'),
      step('publish-3', 'push', '发布当前分支', 'git push -u origin HEAD', '普通推送不会强制覆盖远程。'),
    ],
  },
  {
    id: 'undo-pushed', title: '撤销已经推送的提交', need: '线上提交有问题，需要撤回', risk: 'caution', recommended: true,
    description: '用反向提交抵消问题变化，再普通推送；不重写团队已经看到的历史。',
    context: '适合 main、release 等共享分支。', outcome: '代码效果被撤销，历史保持追加且可审计。', rollback: '再次 revert 这个反向提交即可恢复变化。',
    steps: [
      step('undo-1', 'fetch', '确认远程最新状态', 'git fetch origin --prune', '避免基于过期引用执行恢复。'),
      step('undo-2', 'revert', '创建反向提交', 'git revert --no-edit HEAD', '保留原提交，追加一个抵消它的提交。', { target: 'HEAD' }),
      step('undo-3', 'push', '发布恢复提交', 'git push origin HEAD', '团队成员通过正常 pull 获得修复。'),
    ],
  },
  {
    id: 'integrate-release', title: '把功能整合到共享分支', need: '功能已完成，要合并交付', risk: 'caution', recommended: false,
    description: '先保存现场并更新目标分支，再使用合并提交保留完整上下文。',
    context: '适合团队交付。', outcome: '共享分支纳入功能提交，分叉时产生合并提交。', rollback: '未推送时可用恢复点。已推送时需核对合并提交的主线父提交再生成反向提交。',
    steps: [
      step('release-1', 'fetch', '更新远程引用', 'git fetch origin --prune', '先建立真实远程视图。'),
      step('release-2', 'switch', '切换到目标分支', 'git switch main', '合并发生在当前所在分支。', { branch: 'main' }),
      step('release-3', 'pull', '更新目标分支', 'git pull --ff-only', '避免覆盖队友刚交付的内容。'),
      step('release-4', 'merge', '合并功能分支', 'git merge --no-edit feature/new-work', '保留双方拓扑与功能上下文。', { target: 'feature/new-work' }),
    ],
  },
  {
    id: 'pause-work', title: '暂停当前工作并切换任务', need: '临时有紧急任务，但还没准备好提交', risk: 'caution', recommended: false,
    description: '把含未跟踪文件的现场放进 stash，切换处理其他任务，回来后再恢复。',
    context: '适合短暂中断；长期工作仍建议提交到个人分支。', outcome: '当前工作被完整保存，可以安全切换分支。', rollback: 'stash 记录仍保留，可重复 apply 检查。',
    steps: [
      step('pause-1', 'stash', '封存工作现场', 'git stash push -u -m "LoomGit: paused work"', '未跟踪文件也纳入保护。', { message: 'LoomGit: paused work' }),
      step('pause-2', 'switch', '切换紧急任务分支', 'git switch main', '干净工作区降低切换风险。', { branch: 'main' }),
    ],
  },
  {
    id: 'recover-local', title: '找回误重置的本地提交', need: '刚才的 reset 让提交“消失”了', risk: 'safe', recommended: false,
    description: '先检查 reflog，再为目标提交建立恢复分支；不立即改写当前分支。',
    context: '适合 reset、rebase 或分支删除后的本地恢复。', outcome: '丢失节点重新获得可见引用，可检查后合并。', rollback: '删除恢复分支即可，不影响当前工作线。',
    steps: [
      step('recover-1', 'reflog', '定位操作前 HEAD', 'git reflog show --date=relative', '从本机引用日志找到目标哈希。'),
      step('recover-2', 'recovery', '建立保护性恢复分支', 'git branch loomgit/rescue <commit>', '只创建引用，不移动当前 HEAD。', { branch: 'loomgit/rescue', target: 'HEAD@{1}' }),
    ],
  },
]

export const recipeMap = Object.fromEntries(recipes.map((recipe) => [recipe.id, recipe])) as Record<string, Recipe>
