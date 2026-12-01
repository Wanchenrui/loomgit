# Dot-source from a development shell to use this workstation's isolated toolchain.
$loomBuild = Join-Path $env:LOCALAPPDATA 'LoomGitBuild'
$loomRustup = Join-Path $loomBuild 'rustup'
$loomToolchain = Join-Path $loomRustup 'toolchains\stable-x86_64-pc-windows-gnu'
$loomBin = Join-Path $loomToolchain 'bin'
$loomLinker = Join-Path $loomToolchain 'lib\rustlib\x86_64-pc-windows-gnu\bin\rust-lld.exe'
if (!(Test-Path -LiteralPath (Join-Path $loomBin 'cargo.exe')) -or !(Test-Path -LiteralPath $loomLinker)) {
    throw "未找到本机隔离 Rust 工具链：$loomToolchain"
}

$env:CARGO_HOME = Join-Path $loomBuild 'cargo'
$env:RUSTUP_HOME = $loomRustup
$env:CARGO_TARGET_DIR = Join-Path $loomBuild 'target-lld'
$env:TEMP = Join-Path $loomBuild 'tmp'
$env:TMP = $env:TEMP
$env:TMPDIR = $env:TEMP
New-Item -ItemType Directory -Path $env:TEMP -Force | Out-Null
$env:CARGO_BUILD_JOBS = '2'
$env:CARGO_PROFILE_RELEASE_BUILD_OVERRIDE_DEBUG = 'true'
$env:CARGO_PROFILE_RELEASE_BUILD_OVERRIDE_STRIP = 'none'
$env:RUSTFLAGS = "-C link-self-contained=yes -C linker-flavor=ld.lld -C linker=$loomLinker"
$env:RUSTC = Join-Path $loomBin 'rustc.exe'
$env:RUSTDOC = Join-Path $loomBin 'rustdoc.exe'
# windres launches GCC's cc1, which must load the UCRT64 copies of its DLLs first.
$env:Path = "C:\msys64\ucrt64\bin;$loomBin;$env:CARGO_HOME\bin;$env:Path"
