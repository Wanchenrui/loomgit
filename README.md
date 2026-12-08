# LoomGit | 织仓

LoomGit 是本地 Git 工作台，提供 Windows 桌面程序、VS Code 扩展，以及适用于 Eclipse 和嵌入式 RCP 的离线插件。三个入口共用 Rust 服务和差异界面，仓库继续由标准 Git 管理。

## 安装 v0.9.0

本地构建的发行件位于 `dist/LoomGit-0.9.0-windows-x64/`。Linux x86_64 独立 daemon 位于 `dist/LoomGit-0.9.0-linux-x64/`。两个目录均附 SHA256SUMS.txt。

| 环境 | 发行文件 | 安装与打开 |
| --- | --- | --- |
| Windows x64 | `LoomGit_0.9.0_x64-setup.exe` | 运行安装包。启动后选择仓库，或运行 `loomgit-desktop.exe <仓库路径>`。 |
| VS Code（Windows / Linux x64） | `loomgit-vscode-0.9.0.vsix` | 选择“从 VSIX 安装”，在 Git 项目中按 Alt+G。 |
| Eclipse / e² studio / NovoStudio | `loomgit-eclipse-p2-0.9.0.zip` | 在“安装新软件 → 添加 → 归档”中选择 ZIP，安装后重启，在项目内按 Alt+G。 |
| 自定义宿主（Windows x64） | `loomgit-daemon.exe` | 通过 `--stdio` 启动 JSON-RPC 服务。 |
| 可选模型插件 | `loomgit-plugin-ai-0.9.0.zip` | 在第 6 栏的插件管理中输入本地 ZIP 绝对路径，安装后配置模型。 |

[下载 v0.9.0](https://github.com/Wanchenrui/loomgit/releases/tag/v0.9.0) | [v0.9.0 测试环境、复现命令和 SHA-256](docs/M5-施工与验收.md)

## 编辑器与离线操作

VS Code 在工作区所在的 Windows 或 Linux x64 主机启动守护进程。移动光标可查看行尾归属，点击函数上方的演进入口查阅指定行区间的提交。SCM 文件时间线可对照历史提交、操作恢复点和回收站原件。Eclipse 在编辑器状态栏显示归属，通过右键菜单查看演进并使用原生比较器。

工作台中按 `z` 或 `Ctrl+Z` 撤销上一步，第 5 栏可以核对要回退的操作范围。第 4 栏提供团队配方与离线摆渡。配方读取工作区的 `.loomgit/recipes.toml`，导入 Bundle 时在核对基底和引用后填写新分支名称。应用补丁遇到冲突时进入四窗格合并工作台。

## 协同与工程文件评审

在工作台按 `6` 可以连接 GitHub、GitHub Enterprise Server 或 GitLab，起草和审阅 PR/MR，查看审批、讨论与流水线，并将审阅分支检出到单独的工作树。企业证书使用 Git 的 `http.sslCAInfo` 配置。Forge 使用系统 curl 发出同步 HTTPS 请求。Windows 令牌由当前用户的 DPAPI 加密。Linux 使用 Secret Service 或部署环境提供的加密密钥。

打开 STM32、Renesas、Eclipse CDT 和 Keil 工程配置的差异时，切换到“语义视图”可以按参数或 XML 节点查看实际变化。回到“原始文本”可以继续按行暂存。内置对比器使用 wasmi 执行。仓库提供的 Wasm 插件需要在插件管理面板中授予信任。

## 合并、历史与工作树

发生冲突时在四窗格工作台对照双方和基线。语法魔杖合并可交换的导入、函数和声明，剩余冲突可在结果窗格逐块确认。历史图支持 Smartlog 聚焦、按路径或代码内容查找提交，以及拖动重排、合并提交和回滚堆叠分支。资产区可以新建关联工作树并在宿主新窗口打开，原工程的编译缓存继续保留。

## 按行组织一次提交

1. 在工作区差异中选择块头、单行或多行，按 Space 暂存。暂存区支持相同操作取消暂存。
2. 按 M 将改动分配给篮子。默认提交排除“本地调试 - 勿提交”中的改动。按 D 丢弃的内容可在七天内从回收站恢复。
3. 打开提交面板填写标题和多段正文，按需选择 Sign-off、Change-Id、Amend 或 Git 签名。

差异预览支持 UTF-8、带 BOM 的 UTF-8、GB18030/GBK 与 Shift-JIS，并读取 `.gitattributes` 中的 `working-tree-encoding`。行级操作保留未选行的原始字节、行尾和末尾换行状态。

## 源码与开发

`crates/` 包含 Git 核心、协议、原字节补丁引擎和 daemon。`packages/ui-kit/` 是共用工作台，`apps/desktop-tauri/` 是桌面入口，`extensions/` 包含 Web、VS Code 与 Eclipse 宿主。前代 Electron 应用和回归用例保存在 `app/`。

Windows 构建使用 Rust、pnpm，并在构建 Eclipse 时使用 JDK 21 和 Maven 3.9。PowerShell 工具链脚本只设置当前进程环境。完整步骤见[构建与复核](docs/M3-施工与验收.md#离线发行构建与复核)。
