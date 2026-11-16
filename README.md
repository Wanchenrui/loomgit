# LoomGit 织仓

织仓是面向 Windows 的 Git 图形客户端。工作台提供提交图、文件差异、逐文件暂存和本地提交。操作组合把分支、同步、整合和恢复步骤放到同一处核对。浏览器提供演示仓库与 3D 操作说明。

## 启动

准备 Windows x64、Node.js 22.12+ 和 Git for Windows 2.41+，确保 `git.exe` 在 `PATH` 中。在本目录运行：

```powershell
npm ci
npm run desktop:dev
```

启动本地生产构建：

```powershell
npm run build
npm run desktop:start
```

`npm run dev` 启动浏览器演示。生产浏览器预览使用 `npm run build` 和 `npm run preview`，首次成功加载后可离线打开，3D 场景也会缓存。

## 日常操作

1. 点击 **连接仓库**。选择仓库根目录或其中任意子目录，也可从 HTTPS／SSH 克隆到空目录。下次启动可以从 **最近打开** 进入仓库。
2. 在 **变更文件** 中点文件名查看差异。文件同时有两种改动时，在弹窗中切换 **工作区** 和 **已暂存**。
3. 使用行尾按钮暂存或取消暂存。点击 **提交已暂存** 或 **提交全部**，填写说明后执行。通过 **操作库 → 发布当前分支** 单独推送。
4. 点击提交图中的节点查看提交差异、摘取提交、生成反向提交或创建恢复分支。处理合并提交时，核对组合中的主线父提交序号。
5. 用 `Ctrl+K` 查找操作和组合。组合中的每一步都有独立参数，可选择远程、分支、提交或提交范围。

HTTPS 私有仓库可沿用 Git 凭据管理器。克隆时也可以填写 PAT，已打开仓库通过 **仓库连接 → 更新令牌** 修改对应 HTTPS 远程的 PAT。勾选保存后使用 Windows 安全存储加密。SSH 使用现有 Git/SSH 配置。

## 皮肤与更新

点右上角 **设置**，选择暗黑、纯白或深蓝，也可以选择 JPG、PNG 或 WebP 作为背景。图片大小上限为 20 MB。皮肤和图片保存在当前设备，切换回预设后可再次使用已保存的图片。

桌面版启动时和运行期间会自动检查更新。也可以从 **设置 → 软件更新** 手动检查。安装版下载完成后可点击 **重启并安装**，免安装版可以打开新版 ZIP 的下载链接。

从 0.3.0 起支持自动检查。旧版用户可以先从 [GitHub Releases](https://github.com/Wanchenrui/loomgit-releases/releases/latest) 下载一次新版。

## 同步与恢复

- **获取** 更新远程跟踪引用。**快进同步** 获取已配置的上游分支并执行快进，历史分叉时停止。首次发布的组合会跳过尚无上游的快进步骤。
- 普通推送采用明确的目标分支。强制推送需要核对上游分支及其提交，后续 fetch 也不会替换已核对的租约。
- 组合开始前核对当前分支和 HEAD。可回滚的组合使用 `refs/loomgit/` 下的引用保存执行前提交、暂存区和工作区。自动保护快照与用户的普通 stash 分开保留。
- 在 **恢复记录** 中选择 **回到此节点前**，可恢复起始检出、组合改动过的已有分支及保存的改动。回滚前新增的未提交改动另存，可在 **查看命令与保护引用** 找到。组合新建的分支保留。
- 仓库已有后续提交时，可以用 **从备份创建分支** 找回旧提交。用 **查看引用日志** 选择 reflog 中的提交也可建立恢复分支。远程发布需通过独立 Git 操作处理。
- 织仓发起的冲突可从该次记录退出并回滚。回滚会保存冲突文件的当前内容，可用 **找回冲突文件** 建立分支。需要继续合并、变基或逐行解决冲突时，使用 Git 或已有编辑器，再刷新快照。

## 维护

| 模块 | 职责 |
| --- | --- |
| `shared/plan.mjs` | 操作字段、校验、风险、Git 参数与预览 |
| `shared/diagnostics.mjs` | 错误规则与证据脱敏 |
| `desktop/git-repository.cjs` | Git 进程、规范仓库路径、状态解析和提交图数据 |
| `desktop/git-service.cjs` | 串行执行、远程选择、差异、索引和 reflog |
| `desktop/recovery.cjs`、`desktop/storage.cjs` | 恢复引用、回滚和跨仓库记录持久化 |
| `src/hooks/use-workbench.ts`、`src/lib/plans.ts` | 工作台请求状态、组合草稿和预览上下文 |

```powershell
npm test
npm run lint
npm run build
```

回归测试使用临时仓库和本地裸远程，覆盖首个提交、中文路径、选中暂存、冲突回滚、跨分支恢复、租约拒绝、游离 HEAD、SHA-256 仓库和旧恢复记录迁移。

Vite 将界面依赖打包到 `dist/`。桌面主进程调用系统 Git，并通过 `electron-updater` 处理安装版更新。

### 发布 Windows 新版

源码保存在 [私有仓库](https://github.com/Wanchenrui/loomgit)，安装包、免安装 ZIP 和更新元数据发布到 [公开版本仓库](https://github.com/Wanchenrui/loomgit-releases)。发布需要有版本仓库写权限的 GitHub CLI 会话。

1. 更新 `package.json` 和锁文件的版本号，完成检查并将源码提交推送到私有仓库。
2. 运行 `npm run desktop:dist`，生成 `release/` 中的安装包、ZIP、`latest.yml` 和安装包块映射。
3. 运行 `npm run release:publish -- <发布说明文件>`。脚本把产物上传到草稿，确认文件齐备后公开发布。
