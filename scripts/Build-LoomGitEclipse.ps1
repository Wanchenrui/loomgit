param(
    [string]$Daemon,
    [string]$LinuxDaemon,
    [string]$WebDirectory,
    [string]$Zig = $env:LOOMGIT_ZIG,
    [string]$Clang,
    [string]$MuslHeaders,
    [string]$TargetRepository = 'https://download.eclipse.org/releases/2024-06'
)
$ErrorActionPreference = 'Stop'
$loomWorkspace = Split-Path $PSScriptRoot
. "$PSScriptRoot\Use-LoomGitJava.ps1"
. "$PSScriptRoot\Use-LoomGitRust.ps1"
if (!$Daemon) {
    & cargo build --locked --release -p loomgit-daemon --manifest-path "$loomWorkspace\Cargo.toml"
    if ($LASTEXITCODE) { throw 'Daemon build failed' }
    $Daemon = "$env:CARGO_TARGET_DIR\release\loomgit-daemon.exe"
}
$version = & $Daemon --version
if ($LASTEXITCODE -or $version -notmatch '\b0\.9\.0\b') { throw "M5 daemon 0.9.0 required: $version" }
if ((Get-Item -LiteralPath $Daemon).Length -ge 8000000) { throw 'Windows daemon exceeds 8 MB' }
$eclipse = Join-Path $loomWorkspace 'extensions\eclipse'
$bin = Join-Path $eclipse 'com.loomgit.eclipse.core\bin'
$web = Join-Path $eclipse 'com.loomgit.eclipse.ui\web'
& "$eclipse\Build-Gson.ps1" -BuildRoot $loomBuild
$win = Join-Path $bin 'win32-x86_64'
New-Item -Force -ItemType Directory $win,$web | Out-Null
Copy-Item -LiteralPath $Daemon -Destination (Join-Path $win 'loomgit-daemon.exe') -Force
if (!$LinuxDaemon) {
    $linuxTarget = 'x86_64-unknown-linux-musl'
    if ($linuxTarget -notin (& rustup target list --installed)) {
        & rustup target add $linuxTarget
        if ($LASTEXITCODE) { throw 'Linux Rust target installation failed' }
    }
    $flags = $env:RUSTFLAGS
    $oldTargetFlags = $env:CARGO_TARGET_X86_64_UNKNOWN_LINUX_MUSL_RUSTFLAGS
    $oldBuildFlags = $env:CARGO_BUILD_RUSTFLAGS
    $oldHostLinker = $env:CARGO_TARGET_X86_64_PC_WINDOWS_GNU_LINKER
    try {
        $crossEnv = @{}
        $settings = @{}
        if ($Clang) {
            $toolPath = (Resolve-Path -LiteralPath $Clang).Path
            $headers = (Resolve-Path -LiteralPath $MuslHeaders).Path
            $settings = @{
                LOOMGIT_MUSL_CLANG = $toolPath
                LOOMGIT_MUSL_HEADERS = $headers
                PYTHONPATH = $PSScriptRoot + ';' + $env:PYTHONPATH
                PYTHONDONTWRITEBYTECODE = '1'
                CC_x86_64_unknown_linux_musl = 'python -m loomgit_musl_cc'
                CXX_x86_64_unknown_linux_musl = 'python -m loomgit_musl_cc'
                AR_x86_64_unknown_linux_musl = (Resolve-Path (Join-Path (Split-Path $toolPath) 'llvm-ar.exe')).Path
                CRATE_CC_NO_DEFAULTS = '1'
                CFLAGS_x86_64_unknown_linux_musl = '-Os -ffunction-sections -fdata-sections -fPIC'
            }
        } elseif (!$env:CC_x86_64_unknown_linux_musl) {
            if (!$Zig) { $Zig = (Get-Command zig -ErrorAction SilentlyContinue).Source }
            if (!$Zig) { throw 'Set -Zig <zig.exe>, CC_x86_64_unknown_linux_musl or -LinuxDaemon <ELF> for Linux grammar compilation.' }
            $toolPath = (Resolve-Path -LiteralPath $Zig).Path
            $settings = @{
                Path = (Split-Path $toolPath) + ';' + $env:Path
                CC_x86_64_unknown_linux_musl = (Split-Path -Leaf $toolPath) + ' cc -target x86_64-linux-musl'
                AR_x86_64_unknown_linux_musl = (Get-Command ar -ErrorAction Stop).Source
                CRATE_CC_NO_DEFAULTS = '1'
                CFLAGS_x86_64_unknown_linux_musl = '-Os -ffunction-sections -fdata-sections -fPIC'
            }
        }
        foreach ($entry in $settings.GetEnumerator()) {
            $crossEnv[$entry.Key] = [Environment]::GetEnvironmentVariable($entry.Key)
            [Environment]::SetEnvironmentVariable($entry.Key,$entry.Value)
        }
        $env:CARGO_TARGET_X86_64_UNKNOWN_LINUX_MUSL_RUSTFLAGS = $flags
        $env:CARGO_BUILD_RUSTFLAGS = '-C link-self-contained=yes'
        $env:CARGO_TARGET_X86_64_PC_WINDOWS_GNU_LINKER = $loomLinker
        Remove-Item Env:RUSTFLAGS
        $linuxBuild = Join-Path $loomBuild 'target-eclipse-linux'
        & cargo rustc --locked --release -p loomgit-daemon --bin loomgit-daemon --manifest-path "$loomWorkspace\Cargo.toml" --target-dir $linuxBuild --target $linuxTarget -- -C link-arg=--icf=all
        if ($LASTEXITCODE) { throw 'Linux daemon cross-build failed' }
        $LinuxDaemon = Join-Path $linuxBuild "$linuxTarget\release\loomgit-daemon"
    } finally {
        foreach ($key in $crossEnv.Keys) { [Environment]::SetEnvironmentVariable($key,$crossEnv[$key]) }
        $env:CARGO_BUILD_RUSTFLAGS = $oldBuildFlags
        $env:CARGO_TARGET_X86_64_PC_WINDOWS_GNU_LINKER = $oldHostLinker
        $env:RUSTFLAGS = $flags
        $env:CARGO_TARGET_X86_64_UNKNOWN_LINUX_MUSL_RUSTFLAGS = $oldTargetFlags
    }
}
if ((Get-Item -LiteralPath $LinuxDaemon).Length -ge 8000000) { throw 'Linux daemon exceeds 8 MB' }
$elf = [IO.File]::ReadAllBytes((Resolve-Path -LiteralPath $LinuxDaemon).Path)
if ($elf.Length -lt 64 -or [BitConverter]::ToString($elf,0,6) -ne '7F-45-4C-46-02-01' -or
    [BitConverter]::ToUInt16($elf,18) -ne 62 -or
    ![Text.Encoding]::ASCII.GetString($elf).Contains($version.Trim())) {
    throw 'Expected an x86_64 Linux ELF matching the Windows daemon version.'
}
$linux = Join-Path $bin 'linux-x86_64'
New-Item -Force -ItemType Directory $linux | Out-Null
Copy-Item -LiteralPath $LinuxDaemon -Destination (Join-Path $linux 'loomgit-daemon') -Force
Push-Location $loomWorkspace
try {
    if ($WebDirectory) {
        $dist = (Resolve-Path -LiteralPath $WebDirectory).Path
        if (!(Test-Path -LiteralPath "$dist\index.html" -PathType Leaf) -or !(Test-Path -LiteralPath "$dist\assets" -PathType Container)) {
            throw 'Expected a built @loomgit/host-web directory'
        }
    } else {
        $dist = Join-Path $loomBuild ('eclipse-web-' + [guid]::NewGuid().ToString('N'))
        & pnpm --filter '@loomgit/host-web' exec vite build --outDir $dist
        if ($LASTEXITCODE) { throw 'Workbench build failed' }
    }
    $assets = Join-Path $web 'assets'
    if (Test-Path -LiteralPath $assets) {
        $resolved = (Resolve-Path -LiteralPath $assets).Path
        if ($resolved -ne [IO.Path]::GetFullPath($assets)) { throw 'Unexpected generated assets directory' }
        foreach ($old in Get-ChildItem -LiteralPath $resolved -File) {
            if (!(Test-Path -LiteralPath (Join-Path "$dist\assets" $old.Name))) { Remove-Item -LiteralPath $old.FullName -Force }
        }
    }
    Copy-Item -LiteralPath "$dist\assets","$dist\index.html" -Destination $web -Recurse -Force
    & mvn -B -ntp -f "$eclipse\pom.xml" "-Dloomgit.target=$TargetRepository" clean package
    if ($LASTEXITCODE) { throw 'Eclipse Tycho build failed' }
    $archive = Get-Item "$eclipse\com.loomgit.eclipse.repository\target\com.loomgit.eclipse.repository-0.9.0.zip"
    $publish = Join-Path $loomWorkspace 'dist\LoomGit-0.9.0-windows-x64'
    New-Item -Force -ItemType Directory $publish | Out-Null
    $output = Join-Path $publish 'loomgit-eclipse-p2-0.9.0.zip'
    Copy-Item -LiteralPath $archive.FullName -Destination $output -Force
    Get-FileHash -LiteralPath $output
} finally { Pop-Location }
