# LoomGit 工程文件语义对比

随包的 `embedded-diff.wasm` 由同目录的 Rust 源码生成。服务和桌面端在编译时嵌入清单和模块。查看 .ioc、.scfg、.cproject、.project 或 .uvprojx 的差异会调用插件，切回原始差异可以逐行暂存。解析失败时，工作台保留原始差异。

## 构建

安装 Rust 的 wasm32v1-none 目标。在普通 Rust 开发环境中，从本目录运行以下命令，复制 release 目录下的 loomgit_embedded_diff.wasm 至本目录并命名为 embedded-diff.wasm。

```sh
rustup target add wasm32v1-none
RUSTFLAGS="-C target-cpu=mvp" cargo build --locked --release --target wasm32v1-none
```

本机隔离工具链从仓库根目录执行以下 PowerShell 命令。

```powershell
. .\scripts\Use-LoomGitRust.ps1
. .\scripts\Use-LoomGitJava.ps1
$env:CARGO_TARGET_X86_64_PC_WINDOWS_GNU_LINKER = $loomLinker
$env:CARGO_BUILD_RUSTFLAGS = '-C link-self-contained=yes'
$env:CARGO_TARGET_WASM32V1_NONE_RUSTFLAGS = '-C target-cpu=mvp'
Remove-Item Env:RUSTFLAGS
cargo build --manifest-path packages/plugin-embedded-diff/Cargo.toml --locked --release --target wasm32v1-none --target-dir "$loomBuild/target-embedded-guest"
if ($LASTEXITCODE -eq 0) {
    Copy-Item "$loomBuild/target-embedded-guest/wasm32v1-none/release/loomgit_embedded_diff.wasm" packages/plugin-embedded-diff/embedded-diff.wasm
}
```

## 第三方插件

用户插件放在 `<LOOMGIT_STATE_DIR>/plugins/<目录>/plugin.toml` 或同目录的 plugin.json。仓库使用 .loomgit/plugins.toml 或 plugins.json。文件可声明一个插件，或通过顶层 plugins 数组声明多个插件。同一 ID 依次优先使用内置、用户和仓库插件。模式匹配文件名，支持完整名称和以星号开头的后缀。

仓库清单中的 wasm 路径必须位于清单目录下。通过工作台插件面板确认信任后，服务将清单内容和模块字节的指纹存入用户状态目录。更换模块或修改权限需要重新确认。

```toml
[[plugins]]
id = "team.parameters"
name = "板级参数"
patterns = ["*.board"]
capabilities = ["diff.structured"]

[plugins.rules]
separator = "="
ignore = ["^generatorTimestamp$"]
groups = [{ name = "时钟", pattern = "^clock[.]" }]
```

来宾使用 WebAssembly MVP 整数、浮点、线性内存和函数表。宿主先验证原模块、拒绝外部导入，再向控制流基本块插入私有燃料计量并限制内存增长。处理后的模块再次通过 wasmi 校验。内置模块随发行件压缩封装，发布校验会解压并逐字节核对源 Wasm。

一个 Wasm 实例处理一次调用，使用 16 MiB 线性内存上限。第三方模块每次获得 24,000 个计量单位，随包语义解析模块每次获得 100,000,000 个计量单位。宿主只接收模块导出的 memory、alloc 和相应能力方法。输入是 UTF-8 JSON 的字节。宿主调用 `alloc(len: i32) -> i32`，向返回地址复制输入，再调用 `(ptr: i32, len: i32) -> i64`。结果高 32 位是输出地址，低 32 位是 UTF-8 JSON 输出字节数。包含 error 字符串的对象将向调用者报告解析失败。

| 能力 | Wasm 导出 | 输入和返回值 |
| --- | --- | --- |
| diff.structured | normalize_diff | 每次接收一个版本的 `{path,text}`，返回 `[[分组,键,值], ...]`。宿主比较归一化后的多重集合。 |
| recipe.provider | recipe | 接收调用者 input，返回候选计划。声明式插件可直接在清单中写 recipe。执行仍通过已有 Plan 预检及事务。 |
| forge.provider | forge_request | 接收调用者 input，返回 `{method,path,body?}`。清单列出 domains。宿主 Forge 网关核验仓库远端和允许域后执行请求。 |

从根目录运行 `cargo test --release -p loomgit-plugin-host` 验证沙箱和规则。设置 LOOMGIT_DAEMON 为发行件的绝对路径后，运行 `node --test tests/plugins-m4.test.cjs` 验证实际 stdio 协议、可恢复故障及原编码文件读取。
