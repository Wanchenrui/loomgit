param(
    [Parameter(Mandatory)][string]$PlatformArchive,
    [Parameter(Mandatory)][string]$TargetRepository,
    [Parameter(Mandatory)][string]$SiteArchive
)
$ErrorActionPreference = 'Stop'
$workspaceRoot = Split-Path (Split-Path $PSScriptRoot)
. "$workspaceRoot\scripts\Use-LoomGitJava.ps1"
$base = Join-Path $env:LOCALAPPDATA ('LoomGitBuild\p2-smoke-' + [guid]::NewGuid().ToString('N'))
$site = Join-Path $base 'site'
New-Item -ItemType Directory -Force $site | Out-Null
& tar.exe -xf (Resolve-Path -LiteralPath $SiteArchive).Path -C $site
if ($LASTEXITCODE -or !(Test-Path -LiteralPath "$site\content.jar")) { throw 'Invalid offline P2 ZIP' }
Add-Type -AssemblyName System.IO.Compression.FileSystem
$content = [IO.Compression.ZipFile]::OpenRead("$site\content.jar")
try {
    $reader = [IO.StreamReader]::new($content.GetEntry('content.xml').Open())
    try { [xml]$metadata = $reader.ReadToEnd() } finally { $reader.Dispose() }
} finally { $content.Dispose() }
$core = $metadata.SelectSingleNode("//unit[@id='com.loomgit.eclipse.core']")
if ($core.SelectSingleNode(".//instruction[@key='zipped']").InnerText.Trim() -ne 'true') { throw 'Core must install as a directory.' }
$configure = $core.SelectSingleNode(".//instruction[@key='configure']").InnerText
if ($configure -notlike '*chmod(*bin/linux-x86_64/loomgit-daemon,permissions:755)*') { throw 'Missing Linux install-time permissions.' }
$localSite = ([uri]$site).AbsoluteUri
foreach ($target in 'egit','cdt') {
    $run = Join-Path $base $target
    New-Item -ItemType Directory $run | Out-Null
    & tar.exe -xf (Resolve-Path -LiteralPath $PlatformArchive).Path -C $run
    if ($LASTEXITCODE) { throw 'Invalid Eclipse platform archive' }
    $install = Join-Path $run 'eclipse'
    $launcher = (Get-ChildItem "$install\plugins\org.eclipse.equinox.launcher_*.jar" | Select-Object -First 1).FullName
    $director = @('-jar',$launcher,'-nosplash','-install',$install,'-configuration',"$install\configuration",'-application','org.eclipse.equinox.p2.director','-roaming','-destination',$install,'-bundlepool',$install,'-profile','SDKProfile','-consolelog')
    $features = if ($target -eq 'egit') { 'org.eclipse.egit.feature.group,org.eclipse.cdt.feature.group' } else { 'org.eclipse.cdt.feature.group' }
    & java @director -repository $TargetRepository -installIU $features
    if ($LASTEXITCODE) { throw "Target platform installation failed: $target" }
    & java @director -repository $localSite -installIU 'com.loomgit.eclipse.feature.feature.group'
    if ($LASTEXITCODE) { throw "Offline LoomGit installation failed: $target" }
    $native = Join-Path $install 'plugins\com.loomgit.eclipse.core_0.9.0\bin\win32-x86_64\loomgit-daemon.exe'
    if (!(Test-Path -LiteralPath $native -PathType Leaf)) { throw 'P2 did not install the native executable.' }
    & "$PSScriptRoot\Run-InstalledSmoke.ps1" -Install $install -Target $target -RunDirectory "$run\smoke" -CdtEditor
    if ($LASTEXITCODE) { throw "Workbench smoke failed: $target" }
}
Write-Output "Verified $base"
