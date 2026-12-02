# LoomGit · 织仓

LoomGit 是本地 Git 工作台，提供 Windows 桌面程序、VS Code 扩展，以及适用于 Eclipse 和嵌入式 RCP 的离线插件。三个入口共用 Rust 服务和差异界面，仓库继续由标准 Git 管理。

## 安装 v0.6.0

本地构建的发行件位于 `dist/LoomGit-0.6.0-windows-x64/`。Linux x86_64 独立 daemon 位于 `dist/LoomGit-0.6.0-linux-x64/`。两个目录均附 SHA256SUMS.txt。

| 环境 | 发行文件 | 安装与打开 |
| --- | --- | --- |
| Windows x64 | `LoomGit_0.6.0_x64-setup.exe` | 运行安装包。启动后选择仓库，或运行 `loomgit-desktop.exe <仓库路径>`。 |
| VS Code（Windows x64） | `loomgit-vscode-0.6.0.vsix` | 选择“从 VSIX 安装”，在 Git 项目中按 Alt+G。 |
| Eclipse / e² studio / NovoStudio | `loomgit-eclipse-p2-0.6.0.zip` | 在“安装新软件 → 添加 → 归档”中选择 ZIP，安装后重启，在项目内按 Alt+G。 |
| 自定义宿主（Windows x64） | `loomgit-daemon.exe` | 通过 `--stdio` 启动 JSON-RPC 服务。 |

[前一版本 v0.5.0](https://github.com/Wanchenrui/loomgit/releases/tag/v0.5.0) · [v0.6.0 测试环境、复现命令和 SHA-256](docs/M3-施工与验收.md)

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
