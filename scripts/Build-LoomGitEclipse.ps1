param(
    [string]$Daemon,
    [string]$LinuxDaemon,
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
if ($LASTEXITCODE -or $version -notmatch '\b0\.5\.0\b') { throw "M2 daemon 0.5.0 required: $version" }
$eclipse = Join-Path $loomWorkspace 'extensions\eclipse'
$bin = Join-Path $eclipse 'com.loomgit.eclipse.core\bin'
$web = Join-Path $eclipse 'com.loomgit.eclipse.ui\web'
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
        $env:CARGO_TARGET_X86_64_UNKNOWN_LINUX_MUSL_RUSTFLAGS = $flags
        $env:CARGO_BUILD_RUSTFLAGS = '-C link-self-contained=yes'
        $env:CARGO_TARGET_X86_64_PC_WINDOWS_GNU_LINKER = $loomLinker
        Remove-Item Env:RUSTFLAGS
        $linuxBuild = Join-Path $loomBuild 'target-eclipse-linux'
        & cargo build --locked --release -p loomgit-daemon --manifest-path "$loomWorkspace\Cargo.toml" --target-dir $linuxBuild --target $linuxTarget
        if ($LASTEXITCODE) { throw 'Linux daemon cross-build failed' }
        $LinuxDaemon = Join-Path $linuxBuild "$linuxTarget\release\loomgit-daemon"
    } finally {
        $env:CARGO_BUILD_RUSTFLAGS = $oldBuildFlags
        $env:CARGO_TARGET_X86_64_PC_WINDOWS_GNU_LINKER = $oldHostLinker
        $env:RUSTFLAGS = $flags
        $env:CARGO_TARGET_X86_64_UNKNOWN_LINUX_MUSL_RUSTFLAGS = $oldTargetFlags
    }
}
$linux = Join-Path $bin 'linux-x86_64'
New-Item -Force -ItemType Directory $linux | Out-Null
Copy-Item -LiteralPath $LinuxDaemon -Destination (Join-Path $linux 'loomgit-daemon') -Force
Push-Location $loomWorkspace
try {
    $dist = Join-Path $loomBuild ('eclipse-web-' + [guid]::NewGuid().ToString('N'))
    & pnpm --filter '@loomgit/host-web' exec vite build --outDir $dist
    if ($LASTEXITCODE) { throw 'Workbench build failed' }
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
    $archive = Get-Item "$eclipse\com.loomgit.eclipse.repository\target\com.loomgit.eclipse.repository-0.5.0.zip"
    $publish = Join-Path $loomWorkspace 'dist\LoomGit-0.5.0-windows-x64'
    New-Item -Force -ItemType Directory $publish | Out-Null
    $output = Join-Path $publish 'loomgit-eclipse-p2-0.5.0.zip'
    Copy-Item -LiteralPath $archive.FullName -Destination $output -Force
    Get-FileHash -LiteralPath $output
} finally { Pop-Location }
