# LoomGit（织仓）深度功能优化拓展、跨 IDE 插件化架构设计与开发计划（v2.0 架构定稿版）

> [!IMPORTANT]
> **架构定稿核心决议摘要（10 大基石已锁定）**：
> 1. **全场景宿主矩阵**：独立桌面端 + **VS Code** + **标准新版 Eclipse (2023+)** + **嵌入式/工业定制 Eclipse RCP/CDT 衍生版（`STM32CubeIDE`、`Renesas e² studio`、`NanoStudio` 等）**，协议层预留 **JetBrains** 扩展能力。
> 2. **零依赖极速底座**：采用 **Rust 原生守护进程 `loomgit-daemon`（`< 8MB` 单文件零运行时依赖，融合 `gitoxide` + 系统 `git` + `Tree-sitter`）+ Tauri 2.0 桌面壳（安装包 `~10MB`、冷启动 `< 200ms`）+ React 19 微前端（`@loomgit/ui-kit`）**。
> 3. **一屏懒人心流 ↔ 专业手术台**：取消多 Tab 割裂与 Diff 弹窗，重构为类 `lazygit` 的**左窄手风琴状态栈 + 右宽焦点跟随实时联动主画布**；操作组合、错误诊断与按需懒加载的 Three.js 微缩 3D 图解化为情境抽屉与高危确认内嵌沙盘。
> 4. **IDE 双形态与无 EGit 自适应**：「`Alt+G` 闪电呼出浮层（用完 `Esc` 即回代码光标）+ 常驻侧边栏/透视图」双形态；宿主装有 `vscode.git`/`EGit` 时自动协同增强，**遇未预装 EGit 的精简版嵌入式 IDE 时由 LoomGit 自动独立全包文件角标与行内标尺**。
> 5. **嵌入式 Eclipse 稳健兼容层**：脱钩脆弱的旧版 SWT `BrowserFunction`，通过本地回环加密 IPC 驱动 WebView2/WebKit 微前端，保留原生 `Compare Editor` 联动，并提供离线 WebView2 运行时引导与基础 SWT 兜底面板。
> 6. **100% 标准 Git 并行模型**：采用 **「Changelists 分篮子管理（支持锁定“本地调试宏勿提交”篮子）+ 一键可视化 Git Worktrees（秒开分身目录免触发 C 工程全量重编译）+ 标准堆叠分支（`rebase --update-refs`）」**，绝不劫持 `.git/HEAD`。
> 7. **工程与嵌入式专属攻坚**：Rust 核心原生内置 **`UTF-8 / BOM / GB18030 / GBK / Shift-JIS` 原字节流无损行级补丁引擎**（彻底消灭中文注释乱码）与 **Submodule 防呆联动**；`.ioc` / `.scfg` / `.cproject` 等乱序工程 XML 走内置扩展解析器做结构化对比。
> 8. **远端协同聚焦策略**：**P0 集中火力做深做透 `GitHub（含 GHES）` + `GitLab（含企业内网私有化部署、自签证书、多阶段 CI 日志）`** 全流程 PR/MR 行内评审闭环；Gitea、Gitee、Gerrit 等其余平台统一走开放插件接口按需扩展。
> 9. **开放插件与核心零 AI 纯净隔离**：内置 **`JSON/TOML` 声明式配置 + `< 500KB` QuickJS / WASM 安全沙箱**；**核心二进制保持 100% 纯离线确定性（零内置 AI 代码，直通涉密/车规/芯片内网合规审计）**，全部 AI 辅助能力封装为官方可选插件包 `@loomgit/plugin-ai`。
> 10. **防踩坑研发节奏**：M1 跑通 Rust 核心与 Tauri 桌面端后，**M2 立即同步拉通 VS Code 与 Eclipse/STM32CubeIDE 宿主插件骨架**，提前扫清嵌入式环境兼容盲区，M3–M6 三端同步演进。

---

## 一、 现状深度剖析：LoomGit v0.3.1 差异化优势与源码级瓶颈诊断

通过对当前工作区代码库（[package.json](file:///d:/tool/Kimi_Agent_Git可视化替代方案/app/package.json#L1-L96)）的审查，现有 `v0.3.1`（Electron 45 + React 19 + Node CJS 后端约 1,130 行代码）沉淀了极佳的安全基因，但也存在制约跨端与专业化的结构瓶颈：

### 1.1 完整继承并升维的四大差异化基因
1. **声明式操作组合与租约预检**：[plan.mjs](file:///d:/tool/Kimi_Agent_Git可视化替代方案/app/shared/plan.mjs#L3-L126) 的风险分级（`safe`/`caution`/`danger`）、干跑命令预览与 `--force-with-lease=<ref>:<reviewed_head>` 强校验。
2. **不污染用户 Stash 的事务级保护与一键回滚**：[recovery.cjs](file:///d:/tool/Kimi_Agent_Git可视化替代方案/app/desktop/recovery.cjs#L18-L206) 基于独立命名空间 `refs/loomgit/*` 与临时 `GIT_INDEX_FILE` + `commit-tree`（[recovery.cjs](file:///d:/tool/Kimi_Agent_Git可视化替代方案/app/desktop/recovery.cjs#L40-L59)）的无损回滚与忽略文件覆盖保护（`guardIgnoredFiles`）。
3. **3D 拓扑可视化心智**：`OperationScene.tsx` 对复杂 Git 引用移动的三维动态演绎。
4. **结构化凭据脱敏与错误诊断**：[diagnostics.mjs](file:///d:/tool/Kimi_Agent_Git可视化替代方案/app/shared/diagnostics.mjs#L1-L95) 自动抹除敏感令牌并匹配修复建议。

### 1.2 现有代码的七大结构性短板（源码定位与重构靶点）

| 维度 | 现状源码瓶颈定位 | 对用户体验与跨 IDE 落地的制约 |
| :--- | :--- | :--- |
| **1. 暂存粒度与字符编码硬伤** | [git-service.cjs](file:///d:/tool/Kimi_Agent_Git可视化替代方案/app/desktop/git-service.cjs#L390-L405) 仅支持整文件暂存；[git-repository.cjs](file:///d:/tool/Kimi_Agent_Git可视化替代方案/app/desktop/git-repository.cjs#L51) 硬编码 `encoding: 'utf8'` | 无 Hunk/行级暂存与丢弃；遇到嵌入式 C 工程常见的 `GBK / GB2312` 中文注释文件直接乱码甚至损坏编码；无防误提变更集（Changelists）分流。 |
| **2. 冲突解决断层** | [git-service.cjs](file:///d:/tool/Kimi_Agent_Git可视化替代方案/app/desktop/git-service.cjs#L268) 遇冲突直接抛错退出；[diff.ts](file:///d:/tool/Kimi_Agent_Git可视化替代方案/app/src/lib/diff.ts#L45-L49) 跳过 `@@@` 冲突补丁；[README.md](file:///d:/tool/Kimi_Agent_Git可视化替代方案/app/README.md#L48) 要求外部处理 | 变基/合并冲突时被迫切出软件；缺乏四窗格三方合并器、`Continue / Skip / Abort` 序列控制条及语法树级伪冲突自动消解。 |
| **3. 弹窗式纯文本 Diff 体验割裂** | [App.tsx](file:///d:/tool/Kimi_Agent_Git可视化替代方案/app/src/App.tsx#L22-L60) 切分五个孤立 Tab，[DiffReview.tsx](file:///d:/tool/Kimi_Agent_Git可视化替代方案/app/src/components/DiffReview.tsx#L47-L60) 用模态弹窗渲染纯文本，硬截断 100KB/1MB | 点击文件弹窗打断心流；无语法高亮、无上下文展开、无忽略空白与代码移动检测、无 `.ioc/.cproject` 结构化对比。 |
| **4. 历史上限仅 60 条且缺历史手术** | [git-repository.cjs](file:///d:/tool/Kimi_Agent_Git可视化替代方案/app/desktop/git-repository.cjs#L173) 硬编码 `log -n 60`；[CommitGraph.tsx](file:///d:/tool/Kimi_Agent_Git可视化替代方案/app/src/components/CommitGraph.tsx#L25-L108) 全量 DOM 渲染 | 大项目历史不可翻页、不可检索（无路径/`-S` 代码溯源/`-L` 行演进搜索）；无交互式变基（`rebase -i`）、无 `Amend`、无行级 `Blame`。 |
| **5. Git 原语受限与子模块阻断** | [plan.mjs](file:///d:/tool/Kimi_Agent_Git可视化替代方案/app/shared/plan.mjs#L37-L56) `hasControl` 拦截 `\n` 换行符且限 180 字；[git-service.cjs](file:///d:/tool/Kimi_Agent_Git可视化替代方案/app/desktop/git-service.cjs#L190) 遇脏子模块直接报错 | 无法写多行提交说明与 Trailer；Stash 仅支持栈顶；缺失 **Worktree 多工作树、Submodule 联动、Tag、LFS、Bisect、GPG/SSH 签名**。 |
| **6. 远端 GitHub / 内网 GitLab 协同空白** | 仅封装底层 Git HTTPS/SSH 传输 | 无法端内发起/检出/行内评审 PR 与 MR，无法直读 CI Pipeline 失败日志与远端保护分支规则。 |
| **7. Electron/Node 强绑定与粗粒度锁** | [main.cjs](file:///d:/tool/Kimi_Agent_Git可视化替代方案/app/desktop/main.cjs#L89-L185) 强耦合 Electron IPC，安装包 `>100MB`；[git-service.cjs](file:///d:/tool/Kimi_Agent_Git可视化替代方案/app/desktop/git-service.cjs#L94-L99) 读写共用单仓互斥锁 | 1) Fetch 时连查看本地 Diff 都被阻塞，且无文件监听自动刷新；<br>2) 无法零依赖植入未装 Node.js 的 `STM32CubeIDE / e² studio / NanoStudio` 等嵌入式 Eclipse 环境。 |

---

## 二、 标杆开源项目借鉴与宿主 IDE 原生基线对标

### 2.1 GitHub 顶级开源项目精华吸收清单

| GitHub 标杆开源项目 | 开源协议 | 核心借鉴点与在 LoomGit v2.0 中的工程落地 |
| :--- | :--- | :--- |
| **`jesseduffield/lazygit`** | `MIT` | **核心交互灵魂**：单屏多窗格焦点联动、底部情境单键助记栏（`Space` 暂存 / `c` 提交 / `p` 智推 / `z` 撤销 / `?` 面板菜单）、跨历史提交行级补丁拆装（Custom Patch Builder）。 |
| **`facebook/sapling` (ISL)** | `MIT` | **跨端同构架构与 Smartlog 剪枝**：同一套 React 微前端通过 RPC 同时跑在桌面端与 IDE 插件中；引入 **Smartlog 聚焦视图**（自动折叠无关远端陈旧分支，仅聚焦“主干 + 我的分支栈 + 未提交改动”）。 |
| **`Byron/gitoxide` (`gix`)** | `MIT / Apache-2.0` | **Rust 核心加速底座**：在 `loomgit-daemon` 中直接嵌入纯 Rust `gix` 库实现亚毫秒级对象库读取、引用枚举与十万级提交图遍历，彻底规避 Windows 高频派生 `git.exe` 的进程开销。 |
| **`desktop/desktop`** | `MIT` | **选区补丁与认证桥接**：吸收其成熟的连续/离散多行选区 Patch 重算模型，以及 `GIT_ASKPASS` / `SSH_ASKPASS` 本地 IPC 认证弹窗回调机制。 |
| **`MrWangJustToDo/git-diff-view`** | `MIT` | **高性能 React Diff 组件**：集成 `@git-diff-view/react` + Shiki 语法高亮，利用其行级 Widget 槽位承载 **PR/MR 行内评审讨论框** 与 **Hunk/行快捷暂存条**。 |
| **`Wilfred/difftastic` & `Mergiraf`** | `MIT / GPL` | **Tree-sitter AST 语法感知对比与三方自动合并**：在 Rust 侧集成 Tree-sitter 语法树解析，提供“语法魔杖”一键自动合并同一 `.c / .java / .ts` 文件内互不冲突的并行函数修改。 |
| **`arxanas/git-branchless` & `git-absorb`** | `MIT / BSD` | **全局事件溯源撤销与智能吸收**：建立仓库级事件日志驱动全局 `z / Ctrl+Z` 撤销重做；一键分析未暂存 Hunk 自动生成 `fixup!` 吸收进对应历史提交。 |

### 2.2 宿主 IDE 原生 Git 能力红线对标（100% 对齐 + 升维超越）

| 宿主触点与能力域 | VS Code 原生基线 (`vscode.git`) | Eclipse / 嵌入式 RCP 基线 (`EGit` 或无 Git) | LoomGit 插件目标标准（绝不低于原生，全面升维） |
| :--- | :--- | :--- | :--- |
| **日常入口与工作区暂存** | SCM 侧边栏、块/行暂存与丢弃 | `Git Staging View`（部分精简嵌入式 IDE 甚至未装 EGit） | **双形态入口**：既有常驻侧边栏/透视图，更有 **`Alt+G` 闪电浮层（秒开即用、`Esc` 回代码）**；新增 **Changelists 分篮子防误提** 与 **GBK/UTF-8 原字节无损行暂存**。 |
| **编辑器行内反馈** | `QuickDiff` 彩条、悬停预览回退 | 行号标尺 `QuickDiff`、`Show Revision Information` 色温 Blame | 完整提供行号旁增删改色块与一键还原块；新增行尾幽灵字 **Inline Blame + PR/MR 溯源跳转 + 函数演进 CodeLens**（无 EGit 环境由 LoomGit 独立渲染）。 |
| **差异对比与三方合并** | Monaco Diff、内置 3-Way Merge Editor | `org.eclipse.compare` 结构化比较编辑器 | 浮层内毫秒级内嵌预览，双击可无缝调用宿主原生编辑器（保留 C/C++ 宏跳转与 Java JDT 补全），叠加 **AST 语法魔杖一键消解伪冲突 + `.ioc/.scfg` 结构化对比**。 |
| **历史图谱与时间线** | SCM Graph、Explorer `Timeline View` | `History View`、`Repositories View` | **10万+提交 60FPS 虚拟化图谱 + Smartlog 聚焦剪枝**、跟随当前激活编辑器过滤单文件/`-L` 函数历史、拖拽式 `rebase -i` 画布。 |
| **资源树状态装饰器** | Explorer 文件颜色与状态字母 | Project / C/C++ Projects / Package Explorer 角标 | 在 VS Code Explorer 与 Eclipse Project Explorer 实时同步脏状态角标与分支名；**未安装 EGit 的嵌入式 IDE 自动启用 LoomGit 原生 `ILightweightLabelDecorator`**。 |

---

## 三、 核心交互哲学设计：像 Lazygit 一样「懒人极简轻快」，像旗舰软件一样「专业深邃」

> [!TIP]
> **核心 UX 准则：「85% 日常操作一屏单键 3 秒闭环，15% 硬核场景渐进式原地展开」**——让只想“快点把代码存好推上去”的用户零思考成本，让需要“精细拆行、改写历史栈、解复杂冲突”的专家拥有外科手术刀级控制力。

```mermaid
flowchart LR
    subgraph Lite["第一层：懒人极简心流 (日常 85% 场景 · 零弹窗 3秒闭环)"]
        KeyFlow["单键直达助记流 (Space 暂存 / c 提交 / p 智推 / z 撤销)"]
        LivePane["左窄栈 + 右宽实时联动预览 (移到哪儿右侧 <16ms 渲染 Diff/图谱)"]
        OneShip["一键智能同步发布 (自动拉取+变基+推送+refs/loomgit 自动兜底)"]
        AltG["IDE Alt+G 闪电浮窗 (秒呼出 · 提交完 Esc 瞬间回原代码行)"]
    end

    subgraph Gate["渐进式下钻开关 (Enter 进入行级 / 冲突自动切入 / 侧拉抽屉)"]
        Drill["平时彻底隐藏复杂控件 · 按需原地展开"]
    end

    subgraph Pro["第二层：专家级外科手术台 (复杂 15% 场景 · 专业上限不封顶)"]
        LineSurgery["原编码字节级单行暂存 & 跨历史提交搬运代码行"]
        RebaseBoard["拖拽式交互变基画布 & Smart Absorb 智能吸收"]
        MergeStudio["Tree-sitter 语法魔杖 + 四窗格三方合并工作台"]
        CustomPlan["12 步操作组合编排 & GitHub/内网 GitLab 行内深度评审"]
    end

    Lite --> Drill --> Pro
```

1. **一屏焦点联动工作台（告别多 Tab 切换与模态弹窗）**
   - **左栏（紧凑手风琴导航栈，支持数字键 `1–5` 秒切）**：`[1] 变更与篮子 (Changes & Changelists)`、`[2] 分支与远端 (Branches)`、`[3] 提交栈与历史 (Commits)`、`[4] 搁置架与分身目录 (Stash & Worktrees)`、`[5] 时光机快照 (Oplog)`。
   - **右栏（上下文自适应主画布）**：焦点在文件/Stash 时实时渲染语法高亮 Diff；焦点在分支/提交时渲染提交图谱与节点详情；处于冲突态时自动展开为四窗格合并工作台。
   - **情境抽屉与微缩 3D 动效**：`Ctrl+K` 唤出全局命令与操作组合编排抽屉；报错时在顶部内嵌结构化诊断修复条；仅在悬停 `?` 原理提示或确认 `danger` 高危改写操作时，按需懒加载微缩 Three.js 3D 沙盘代入真实分支名演示拓扑变化（日常零内存/GPU 占用）。
2. **「懒人敢闭眼点、专家能精细控」的双层同源动作**
   - 在文件上按 `Space` -> 整文件暂存；按 `Enter` 进入右侧 Diff 行 -> `Space` 逐块/逐行暂存、`d` 逐块丢弃（自动进 7 天防误删回收站 `refs/loomgit/trash/*`）。
   - 点主按钮 `一键同步发布` -> 自动挂接保护快照、拉取快进/变基并推送；展开高级菜单 -> 配置租约强推、多步组合编排或发起 PR/MR。任何操作不满意按一下 `z`（或 `Ctrl+Z`）秒级无损退回！

---

## 四、 六大专业能力域拓展详述

### 4.1 外科手术级无损编码暂存、分篮子管理与免重编 Worktrees
1. **多字符集原字节流无损补丁引擎（嵌入式/传统工程刚需）**
   - Rust 守护进程通过 `chardetng` + `encoding_rs` 自动识别每个文件的真实编码（`UTF-8`、`UTF-8 with BOM`、`GB18030 / GBK`、`Shift-JIS`），UI 层统一解码为 UTF-8 高亮展示，而在构造 Hunk / 单行暂存或丢弃补丁时**严格还原为原文件字节流与原换行符（CRLF/LF）** 执行 `git apply --cached --unidiff-zero`，彻底杜绝中文注释乱码与编码污染。
2. **Changelists 变更集分篮子管理（100% 标准 Git 兼容）**
   - 支持创建任意命名变更篮子（默认含一个带锁的 **`[本地调试·勿提交]`** 保护篮子），可将文件或指定 Hunk 拖入不同篮子；提交时默认自动排除锁定篮子，支持勾选单个篮子独立提交或一键将该篮子转为命名 Stash。
3. **一键可视化 Git Worktrees（嵌入式免全量重编译利器）与全功能 Stash**
   - 一键从任意分支、Tag 或待审 PR/MR 在同级目录秒建关联 Worktree 并调用对应 IDE（VS Code / STM32CubeIDE / Eclipse）打开新窗口，原工作区 `.o / .d` 编译缓存与硬件调试会话完全不受干扰；提供完整 `stash@{0..n}` 列表检视、单文件提取、分支转化与清理。

### 4.2 语义级差异审阅、专属工程文件解析与四窗格冲突中心
1. **专业 Diff 工作台 + 工程配置结构化对比插件**
   - 集成 `@git-diff-view/react` + Shiki 语法高亮，支持忽略空白（`-w`）、跨位置移动块高亮（`--color-moved`）、上下文按需展开及图片对比。
   - **内置工程文件结构化解析插件**：针对 `STM32CubeMX (.ioc)`、`Renesas (.scfg)`、Eclipse `(.cproject / .project)`、Keil `(.uvprojx)` 等图形工具生成的乱序键值/XML 文件，自动按语义节点排序归一化后再对比，一眼看清“到底改了哪个引脚配置或编译器宏定义”。
2. **四窗格三方合并工作台（Ours / Base / Theirs / Result）+ Tree-sitter 语法魔杖**
   - 冲突时顶部常驻 Sequencer 进度控制条（`Continue / Skip / Abort & Rollback`）；内置基于 **Tree-sitter / Mergiraf 思想的语法树自动合并器（“语法魔杖按钮”）**，一键自动合并同一 `.c / .cpp / .java / .ts` 文件内无逻辑重叠的并行修改，并支持 `git rerere` 冲突记忆复用。

### 4.3 十万级 Smartlog 无限提交图与交互式历史手术台
- **Canvas + 虚拟列表 + `gitoxide` 极速遍历**：解除 60 条硬限制，支持 100,000+ 提交大仓 60FPS 滚动，支持 **Smartlog 智能聚焦开关**、文件路径过滤、`-L` 函数/行演进历史与 `-S/-G` 代码片段考古搜索。
- **拖拽式交互变基（`rebase -i --update-refs`）与 Smart Absorb**：通过 Rust 内置 `GIT_SEQUENCE_EDITOR` IPC 拦截器驱动可视化 `Pick / Reword / Edit / Squash / Fixup / Drop` 与顺序拖拽，底层变基自动同步栈上子分支引用；支持一键 `Smart Absorb` 将零碎修复自动融回历史对应提交，以及可视化 **Git Bisect** 二分排障向导。
- **完整提交创作**：解除换行与 180 字限制，支持多行正文、Conventional Commits 向导、Amend、Sign-off、GPG/SSH 签名与 Git Hooks 实时终端流。

### 4.4 聚焦打透双主力托管平台（GitHub + 私有化 GitLab）与开放扩展
- **P0 深度内置双引擎（零阉割体验）**：
  1. **GitHub（Cloud & Enterprise Server）**：OAuth Device Flow 登录、PR 创建（自动读取模板与 `CODEOWNERS`）、Stacked PR 链批量发布与更新、PR 行内代码评审（含 `suggestion` 代码块一键采纳提交）、Actions Checks 状态徽章与失败日志直读、Rulesets 分支保护预检。
  2. **GitLab（SaaS & 企业内网私有化部署 CE/EE）**：原生支持**自定义内网域名/端口与企业自签名根证书（CA/TLS）**、MR 创建与多级审批规则（Approval Rules）展示、Diff Note 行内讨论串与“全部讨论解决门禁”、**GitLab Pipelines -> Stages -> Jobs 多阶段流水线拓扑图**、手动 `manual` 任务触发及失败 Job 日志诊断。
- **其余平台走标准开放插件**：抽象统一 `ForgeProvider` 插件契约，后续对 Gitea、Gitee（码云）、Gerrit（`Change-Id` 与 `refs/for/*`）、云效等平台作为独立轻量插件按需加载，保持核心精悍。

### 4.5 子模块（Submodule）防呆联动、LFS 与离线摆渡支持
- **Submodule 智能防呆工作台**：直观展示驱动库/中间件子模块当前指向提交、脏状态与远端超前/落后情况；当父仓库拉取切换分支时提示一键同步更新子模块；当子模块有修改时提供 **「先提交推送子模块 -> 自动更新父仓子模块指针」** 一键安全组合，彻底杜绝把队友刚升级的公共库指针误回退的事故。
- **LFS 与涉密内网补丁流**：支持 Git LFS 大文件进度与文件锁（Lock/Unlock）管理；支持可视化导出/应用 `.patch`（`format-patch` / `am`）与 `.bundle` 离线包，满足内外网物理隔离环境的代码同步需求。

---

## 五、 跨 IDE 插件化与整体软件架构设计

### 5.1 五层解耦整体架构图（Rust 无头守护进程 + 纯离线确定性隔离）

```mermaid
flowchart TD
    subgraph Hosts["多端宿主外壳层 (Thin Host Shells)"]
        TauriApp["独立桌面端 (Tauri 2.0 · ~10MB 安装包)"]
        VSCodeExt["VS Code 插件 (@loomgit/vscode)"]
        EclipseOSGi["Eclipse & 嵌入式衍生版插件 (STM32CubeIDE / e2 studio / NanoStudio)"]
        JetBrainsStub["预留宿主 (JetBrains JCEF)"]
    end

    subgraph IDENative["宿主原生深度融合触点 (有内置 Git 协同 / 无内置 Git 独立全包)"]
        VSNative["VS Code: Alt+G 闪电浮层 / SCM 协同 / QuickDiff / Inline Blame / CodeLens"]
        ECNative["Eclipse RCP: Alt+G 闪电浮层 / EGit 可选桥接 / 自带轻量角标装饰器 / Compare Editor / Blame 标尺 / SWT 基础兜底"]
    end

    subgraph MicroUI["一屏联动微前端层 (@loomgit/ui-kit - React 19 + @git-diff-view + Canvas + 懒加载 Three.js)"]
        WorkbenchUI["左窄手风琴状态栈 + 右宽实时联动主画布 (Diff / Smartlog 图谱 / 四窗格合并)"]
        DrawersUI["情境抽屉: 操作组合 2.0 / GitHub & GitLab PR·MR 评审台 / 微缩 3D 确认沙盘"]
    end

    subgraph IPCBridge["安全跨端通信层 (@loomgit/protocol)"]
        JSONRPC["JSON-RPC 2.0 双向流 (stdio 管道 / 一次性 Token 鉴权本地 Loopback WebSocket)"]
    end

    subgraph RustCore["100% 纯离线确定性核心守护进程 (loomgit-daemon · Rust <8MB 零外部依赖)"]
        GitEngine["读写分离引擎: gitoxide (gix) 亚毫秒只读池 + 系统 git 串行事务写队列 + 索引锁退避"]
        CodecPatch["多编码无损补丁器 (UTF-8/BOM/GBK/GB18030/Shift-JIS) & Tree-sitter AST 语法合并器"]
        SafetyTime["refs/loomgit/* 事务时光机 2.0 (全局 z 撤销 + 7天防误删回收站) & Changelists 账本"]
        CoreForge["P0 原生协同网关 (GitHub + 内网自签证书 GitLab Adapter)"]
        Sandbox["开放插件宿主: JSON/TOML 声明式引擎 + 内置 <500KB QuickJS / WASM 安全沙箱"]
    end

    subgraph OptPlugins["按需安装可选插件生态 (与核心二进制物理隔离)"]
        StructDiff["内置扩展插件: .ioc / .scfg / .cproject 工程 XML 结构化对比器"]
        ExtraForge["扩展平台插件: Gerrit / Gitea / Gitee / 云效 适配器"]
        AIPlugin["官方可选 AI 插件包 (@loomgit/plugin-ai: Ollama / 内网大模型 / 宿主模型接入)"]
    end

    TauriApp --> MicroUI
    VSCodeExt --> VSNative
    VSCodeExt --> MicroUI
    EclipseOSGi --> ECNative
    EclipseOSGi --> MicroUI
    JetBrainsStub --> MicroUI

    VSNative --> JSONRPC
    ECNative --> JSONRPC
    MicroUI --> JSONRPC
    JSONRPC --> RustCore
    Sandbox --> StructDiff
    Sandbox --> ExtraForge
    Sandbox --> AIPlugin
```

### 5.2 Rust 核心守护进程（`loomgit-daemon`）关键设计

1. **极致轻量与零环境假设**：编译为单个静态链接原生可执行文件（Windows `x64/arm64`、Linux `x64/arm64`、macOS `universal`，体积 `< 8MB`），不依赖系统安装任何 Node.js、Python 或特定 Java 版本，随 `.vsix` 或 Eclipse OSGi `.jar` 插件包直接解压即跑。
2. **读写分离混合引擎（`gix` + 系统 `git` CLI）**：
   - **高频只读路径走内存级 `gitoxide (gix)`**：状态快照、分支引用枚举、历史提交图分页、编辑器行内 `QuickDiff` 基线获取与 `Blame` 计算直接在 Rust 进程内读取 `.git/objects` 与 `commit-graph`，零子进程创建开销，后台正在 `fetch` 大文件时查看本地 Diff 依然 `< 10ms` 瞬时响应。
   - **复杂写事务走受控 `git` CLI 队列**：变基、合并、推送、钩子触发与网络传输调用系统 `git`，保证 100% 遵循用户全局 `.gitconfig`、SSH Agent、GPG 签名及 Hooks 行为，并内置 `.git/index.lock` 自适应指数退避礼让器。
3. **双轨开放插件沙箱与纯离线安全边界**：
   - 核心二进制 **绝不包含任何大模型 SDK 或非授权外网请求代码**，满足军工/车规/芯片企业最高等级静态二进制合规扫描；
   - 内置轻量级 `rquickjs`（`< 500KB`）与 WASM 扩展点：团队可直接放一个 `recipes.toml` 共享工作流，也可编写百行 TypeScript 插件扩展 Gerrit/Gitee 托管平台或专属配置文件语义对比器；当用户主动安装可选的 `@loomgit/plugin-ai` 插件时，其生成的任何提交拆分或操作组合草案仍必须通过 Rust 核心确定性的 `validate_plan` 与 `refs/loomgit/*` 备份沙箱校验后才能执行。

### 5.3 Eclipse 及嵌入式衍生 IDE（`STM32CubeIDE` / `e² studio` / `NanoStudio`）专项适配架构

针对定制 Eclipse RCP 环境跨度大（Java 11–21、Eclipse 4.16–4.34、有的预装旧版 EGit、有的完全未装 EGit）的工程现实，设计三层稳健适配方案：

1. **OSGi 插件零强依赖解耦（`optional` EGit Bridge）**：
   - `com.loomgit.eclipse.core` 与 `com.loomgit.eclipse.ui` **不硬性依赖 `org.eclipse.egit.*`**！在完全没装 EGit 的精简版 `e² studio` / `NanoStudio` 中可直接独立安装运行，由 LoomGit 自带的 `ILightweightLabelDecorator` 渲染 Project Explorer 文件修改角标，由 `IVerticalRulerColumn` 渲染 C/C++ 编辑器行号旁增删色块与 Blame，并通过 `IResource.refreshLocal` 在分支切换/回滚后自动刷新 CDT 索引器。
   - 独立可选桥接包 `com.loomgit.eclipse.egit.bridge`（`resolution:=optional`）：当检测到宿主已安装 EGit 时自动激活，在 `loomgit-daemon` 写操作完成后同步派发 JGit `IndexChangedEvent`，实现与原生 EGit 零冲突丝滑共生。
2. **脱钩 `BrowserFunction` 的本地安全回环通信**：
   - `loomgit-daemon` 启动时在 `127.0.0.1:0` 随机端口开启绑定 `Origin` 校验与一次性 256-bit 随机 Bearer Token 的本地 WebSocket JSON-RPC 通道；SWT `Browser`（优先启用 `SWT.EDGE` WebView2，Linux 启用 WebKit2）加载本地静态微前端资源后直接直连 Rust 守护进程，彻底绕开老版本 Eclipse SWT `BrowserFunction` 跨线程死锁与大字符串序列化卡顿问题！
3. **离线环境与老系统优雅兜底**：
   - 若检测到老旧离线 Windows 工控机缺失 Edge WebView2 Runtime，插件内置一键指向局域网/本地离线 Fixed Runtime 目录的配置项，并自带一个极简纯原生 SWT 基础暂存提交应急面板，确保极端环境下依然能完成日常提交。

### 5.4 VS Code 深度插件化架构（`@loomgit/vscode`）

- 支持 **`Alt+G` 全屏/居中闪电工作台 WebviewPanel（启用极速状态保持）** + **SCM 侧边栏微前端视图**；
- 默认与内置 `vscode.git` 协同共享仓库上下文，叠加编辑器 **行尾幽灵 Blame、函数演进 CodeLens、融合织仓恢复点的 `TimelineProvider` 以及四窗格冲突合并增强编辑器**；同时支持在设置中一键开启完整 SCM 接管模式，并原生兼容 **Remote-SSH / WSL / Dev Containers**（自动加载远端 Linux 版 `loomgit-daemon` 二进制）。

---

## 六、 目标工程目录结构规划（Rust + PNPM + Maven Tycho 混合仓库）

```text
loomgit/
├── crates/                      # Rust 工作空间 (编译产出 <8MB 零依赖 loomgit-daemon)
│   ├── loomgit-protocol/        #   JSON-RPC 2.0 协议结构定义 (自动导出 TypeScript 类型绑定 ts-rs)
│   ├── loomgit-core/            #   核心引擎: gix 只读池、git 事务写队列、refs/loomgit 时光机、Changelists
│   ├── loomgit-patch/           #   多编码无损补丁引擎 (UTF-8/GBK/Shift-JIS) & Tree-sitter AST 语法合并
│   ├── loomgit-forge/           #   P0 原生协同引擎 (GitHub + 支持内网自签证书的 GitLab Adapter)
│   ├── loomgit-plugin-host/     #   JSON/TOML 声明式加载器 & QuickJS / WASM 安全插件沙箱
│   └── loomgit-daemon/          #   跨端独立守护进程入口 (stdio & 本地加密 Loopback WebSocket)
├── packages/                    # 前端微视图与官方可选插件工作空间 (pnpm workspaces)
│   ├── ui-kit/                  #   React 19 一屏联动微前端库 (状态栈、@git-diff-view、Canvas 图谱、懒加载 3D)
│   ├── plugin-embedded-diff/    #   内置扩展插件: .ioc / .scfg / .cproject / XML 工程文件结构化对比器
│   └── plugin-ai/               #   官方可选 AI 插件包 (物理隔离于核心之外: Ollama / 内网大模型 / 宿主模型)
├── apps/
│   └── desktop-tauri/           # Tauri 2.0 独立极速桌面端 (直接内链 loomgit-core crates · 安装包 ~10MB)
├── extensions/
│   ├── vscode/                  # VS Code 插件工程 (.vsix 打包与多平台 daemon 二进制按需分发)
│   └── eclipse/                 # Eclipse & STM32CubeIDE / e2 studio OSGi 插件套件 (Maven Tycho 构建)
│       ├── com.loomgit.eclipse.core/          # 守护进程管理、安全存储、CDT/JDT 资源自动刷新
│       ├── com.loomgit.eclipse.ui/            # Alt+G 浮窗、透视图、无 EGit 原生文件装饰器与 Compare 联动
│       ├── com.loomgit.eclipse.egit.bridge/   # 可选 EGit 共生桥接包 (resolution:=optional)
│       └── com.loomgit.eclipse.repository/    # 离线 P2 Update Site 安装源包 (方便内网嵌入式 IDE 离线安装!)
└── tests/                       # 跨端黄金契约回归测试集 (完整继承原 app/tests 全部边界用例 + GBK/嵌入式专项测试)
```

---

## 七、 后续分阶段开发计划与里程碑（底座先行 + M2 三端早期拉通 · 24 周路线图）

```mermaid
flowchart LR
    M1["M1 (W1-W4): Rust 引擎 + 一屏懒人心流 + Tauri 桌面跑通"] --> M2["M2 (W5-W8): VS Code & Eclipse/嵌入式 IDE 骨架拉通 + 无损行暂存"]
    M2 --> M3["M3 (W9-W12): 四窗格 AST 合并 + 10万级图谱 + Worktrees/Submodule"]
    M3 --> M4["M4 (W13-W16): 插件沙箱 + .ioc 对比 + GitHub/内网 GitLab 全闭环"]
    M4 --> M5["M5 (W17-W20): 三端原生触点深磨 + 可选 AI 插件包"]
    M5 --> M6["M6 (W21-W24): 嵌入式多 IDE 矩阵认证 + 生态插件 + v1.0 发布"]
```

### 7.1 各阶段核心交付物与量化验收红线（DoD）

| 阶段与周期 | 核心研发任务拆解 | 关键交付物 | 量化验收红线（DoD） |
| :--- | :--- | :--- | :--- |
| **M1：Rust 无头核心、一屏联动重构与 Tauri 桌面跑通**<br>*(第 1–4 周)* | 1. 搭建 `crates/` + `packages/` 混合工程，用 Rust 实现 `loomgit-core` 与 `loomgit-daemon`（`gix` 只读池 + `git` 写队列 + 完整移植 `refs/loomgit/*` 事务回滚与计划校验）；<br>2. 重构 `@loomgit/ui-kit` 为类 Lazygit **左窄手风琴栈 + 右宽实时联动预览 + 底部单键助记条**（按需懒加载微缩 3D 沙盘）；<br>3. 构建 **Tauri 2.0** 桌面客户端并迁移现有全部回归测试。 | `loomgit-daemon` (`<8MB`)、`@loomgit/ui-kit`、Tauri 桌面端 `v0.4.0` | 1. 原 `git-workbench.test.cjs` 全部边界场景（首个提交、中文路径、冲突回滚、租约拒绝等）100% 绿灯；<br>2. 桌面安装包 `< 12MB`，冷启动 `< 200ms`，后台 `fetch` 时查看本地 Diff `< 15ms` 零锁阻塞。 |
| **M2：三端插件骨架早期拉通、无损编码行暂存与分篮子管理**<br>*(第 5–8 周)* | 1. **提前拉通 VS Code 与 Eclipse / `STM32CubeIDE` / `e² studio` 插件宿主骨架**：打通本地加密回环通信、`Alt+G` 闪电呼出浮层、有/无 EGit 自适应装饰器与离线 P2 安装包；<br>2. 实现 **`UTF-8/BOM/GBK/Shift-JIS` 原字节流 Hunk/单行暂存与安全丢弃**（带 7 天防误删回收站）；<br>3. 实现 **Changelists 分篮子管理（含 `[本地调试·勿提交]` 锁定篮子）** 与多行提交/Amend/GPG/Hooks 流式输出。 | VS Code 预览版 `.vsix`、Eclipse/嵌入式离线 P2 包、多编码补丁引擎 | 1. 在标准 Eclipse 2024 及真实 `STM32CubeIDE` / `e² studio`（含未装 EGit 环境）成功一键 `Alt+G` 呼出提交并自动刷新 CDT 工程树；<br>2. 对 `GBK` 与 `UTF-8` 混编 `.c/.h` 文件按单行暂存/丢弃后，原文件编码与换行符 **100% 零损坏**。 |
| **M3：四窗格语法合并、10万级 Smartlog 图谱与 Worktrees/Submodule**<br>*(第 9–12 周)* | 1. 交付 **四窗格三方合并工作台** + Sequencer 控制栏 + **Tree-sitter 语法魔杖一键自动合并伪冲突**；<br>2. 研发 Canvas + 虚拟滚动提交图谱、**Smartlog 聚焦剪枝开关**、Pickaxe/`-L` 函数演进检索；<br>3. 实现拖拽式 **交互式变基（`rebase -i --update-refs`）**、**Smart Absorb** 与跨提交拆行；<br>4. 交付 **一键可视化 Git Worktrees（免重编开分身）**、**Submodule 防呆联动**、全功能 Stash/Tag/LFS 与 Bisect 向导。 | 3-Way Merge Studio、Smartlog 虚拟图谱、Worktree & Submodule 中心 | 1. `100,000+` 提交大仓图谱首屏 `< 250ms`、滚动稳定 `60 FPS`；<br>2. C/Java 同文件双端非重叠函数修改冲突可通过“语法魔杖”一键自动合并；<br>3. 一键创建 Worktree 并在新 IDE 窗口打开耗时 `< 2s`，原工程零重编译。 |
| **M4：开放插件沙箱、工程文件结构化对比与 GitHub / 私有化 GitLab 闭环**<br>*(第 13–16 周)* | 1. 在 `loomgit-daemon` 落地 `JSON/TOML` 声明式扩展与 **QuickJS / WASM 安全插件沙箱**；<br>2. 基于插件沙箱交付内置 **`.ioc / .scfg / .cproject` 结构化语义对比器**；<br>3. 深度打透 **GitHub（含 GHES）** 与 **GitLab（含企业内网私有化部署、自签证书、多阶段 CI 日志）** 端内 PR/MR 发起、行内代码评审、`suggestion` 应用与分支保护前置预检。 | QuickJS/WASM 插件宿主、嵌入式配置对比插件、GitHub & GitLab 评审工作台 | 1. 乱序 `.ioc` / `.cproject` 修改可清晰按归一化键值展示差异；<br>2. 在公网 GitHub 与配置自签名 HTTPS 证书的内网 GitLab 环境中，端内完整跑通“提交 -> 起草 PR/MR -> 行内评论与采纳修改 -> 查看失败 CI Job 日志 -> 合并”。 |
| **M5：IDE 原生触点深磨、时光机 2.0 与官方可选 AI 插件包**<br>*(第 17–20 周)* | 1. 打磨 VS Code 与 Eclipse/CDT 编辑器 **行尾 Inline Blame、函数演进 CodeLens、原生 Compare Editor 双向跳转**；<br>2. 完善离线工控机 WebView2 Fixed Runtime 引导与纯原生 SWT 基础应急面板；<br>3. 升级全局 `z / Ctrl+Z` 事件溯源时光机 2.0 与 `.loomgit/recipes.toml` 团队共享组合；<br>4. 独立发布官方可选 **`@loomgit/plugin-ai`** 插件包（对接本地 Ollama / 内网私有模型 / VS Code 宿主模型），确保核心二进制零 AI 代码。 | 三端完整原生触点、`@loomgit/plugin-ai` 独立插件包 | 1. 核心 `loomgit-daemon` 通过纯离线零外发静态审计；<br>2. 安装 AI 插件后，自然语言生成的组合 100% 经由核心确定性校验与快照保护；<br>3. VS Code Remote-SSH 与 Eclipse/CDT 长期运行零 UI 卡顿（UI Freeze = 0）。 |
| **M6：生态扩展包、极端大仓压测与 v1.0 全平台正式发布**<br>*(第 21–24 周)* | 1. 基于 `ForgeProvider` 插件 SDK 提供首批社区/企业示例扩展包（如 Gerrit `Change-Id` / Gitea / Gitee 插件）；<br>2. 完成 Windows / Linux / macOS 桌面端自动更新（兼容旧版引导迁移）、VS Code Marketplace 与 Eclipse 离线 P2 仓库发布流水线；<br>3. 执行 `STM32CubeIDE`、`e² studio`、`NanoStudio`、标准 Eclipse、VS Code 全矩阵兼容性验收与 `v1.0.0` 发布。 | LoomGit `v1.0.0` 全家桶、插件开发文档、全宿主安装包 | 1. 逐项通过 VS Code 与 Eclipse 原生 Git 基线对标表 100% 验收项；<br>2. 全宿主空载内存增量 `< 35MB`，达成“懒人秒开即用、专家上限拉满”的设计目标。 |

---

## 八、 关键工程风险防控清单

> [!WARNING]
> 针对跨桌面/VS Code/嵌入式 Eclipse 多宿主环境，以下四项工程底线将直接纳入 CI 自动化门禁。

1. **多编码与换行符零破坏底线**：建立专用的 `GBK / GB18030 / UTF-8 BOM / CRLF-LF 混合` 自动化黄金测试仓，每次构建强制验证单行暂存、取消暂存、块丢弃、三方合并后未触碰行的原始字节序列 `SHA-256` 100% 一致。
2. **宿主 Git 索引锁（`.git/index.lock`）零死锁底线**：所有只读路径走 `gix` 无锁读取或 `git --no-optional-locks`；写队列内置毫秒级锁存活探测与指数退避礼让，检测到超过 10 秒的无进程僵尸锁时通过内嵌诊断条提供安全一键解锁。
3. **企业内网自签证书与物理隔离离线可用底线**：Rust 网络栈（`rustls` + `rustls-native-certs`）自动信任操作系统根证书库及 `.gitconfig` 中的 `http.sslCAInfo` / `http.proxy`；Eclipse 插件一律提供完整离线 `.zip` P2 Update Site 安装包，不依赖外网即可在内网嵌入式开发机完成安装。
4. **老旧/远程桌面环境自动降级底线**：微缩 Three.js 3D 预览检测无 WebGL 硬件加速时自动静默降级为轻量 2D SVG 动态拓扑图；极端缺失现代浏览器内核的老旧工控系统自动回退至基础原生 SWT 暂存面板，确保业务绝不中断。
