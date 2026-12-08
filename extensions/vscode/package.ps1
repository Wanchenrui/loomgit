param(
    [Parameter(Mandatory)][string]$Daemon,
    [string]$LinuxDaemon = (Join-Path $PSScriptRoot '..\..\dist\LoomGit-0.9.0-linux-x64\loomgit-daemon'),
    [Alias('WebDist')][string]$Web,
    [string]$OutputDirectory = (Join-Path $PSScriptRoot '..\..\dist\LoomGit-0.9.0-windows-x64')
)
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.IO.Compression
Add-Type -AssemblyName System.IO.Compression.FileSystem
$manifest = Get-Content -Raw -Encoding UTF8 (Join-Path $PSScriptRoot 'package.json') | ConvertFrom-Json
# VS Code extension names are unscoped. Keep the pnpm workspace name in the source manifest.
$manifest.name = 'vscode'
$version = $manifest.version
$daemonFile = (Get-Item -LiteralPath $Daemon).FullName
if ((Get-Item -LiteralPath $daemonFile).Length -ge 8000000) { throw 'Windows daemon exceeds 8 MB' }
if ((& $daemonFile --version) -ne "loomgit-daemon $version") { throw 'Daemon and VSIX versions differ.' }
$linuxFile = Get-Item -LiteralPath $LinuxDaemon
if ($linuxFile.Length -ge 8000000) { throw 'Linux daemon exceeds 8 MB' }
$elf = [IO.File]::ReadAllBytes($linuxFile.FullName)
if ([BitConverter]::ToString($elf,0,6) -ne '7F-45-4C-46-02-01' -or [BitConverter]::ToUInt16($elf,18) -ne 62) {
    throw 'Expected an x86-64 Linux daemon.'
}
if (![Text.Encoding]::ASCII.GetString($elf).Contains("loomgit-daemon $version")) { throw 'Linux daemon and VSIX versions differ.' }
if (!$Web) {
    $Web = Join-Path $env:LOCALAPPDATA ('LoomGitBuild\vscode-web-' + [guid]::NewGuid().ToString('N'))
    Push-Location (Join-Path $PSScriptRoot '..\..')
    try {
        & pnpm --filter '@loomgit/host-web' exec vite build --outDir $Web
        if ($LASTEXITCODE) { throw 'Workbench build failed' }
    } finally { Pop-Location }
}
$webDir = (Get-Item -LiteralPath $Web).FullName
if (!(Test-Path -LiteralPath (Join-Path $webDir 'index.html'))) { throw '先构建 @loomgit/host-web。' }
$html = Get-Content -Raw -Encoding UTF8 -LiteralPath (Join-Path $webDir 'index.html')
foreach ($resource in [regex]::Matches($html,'(?:src|href)="\./([^"]+)"')) {
    if (!(Test-Path -LiteralPath (Join-Path $webDir $resource.Groups[1].Value))) { throw "缺少 Web 资源 $($resource.Groups[1].Value)" }
}
[IO.Directory]::CreateDirectory($OutputDirectory) | Out-Null
$output = [IO.Path]::GetFullPath((Join-Path $OutputDirectory "loomgit-vscode-$version.vsix"))
$temp = "$output.$([guid]::NewGuid()).tmp"
$xml = @"
<?xml version="1.0" encoding="utf-8"?>
<PackageManifest Version="2.0.0" xmlns="http://schemas.microsoft.com/developer/vsx-schema/2011">
  <Metadata>
    <Identity Language="en-US" Id="vscode" Version="$version" Publisher="loomgit"/>
    <DisplayName>LoomGit 织仓</DisplayName><Description>多编码行级暂存与分篮子提交工作台</Description>
    <Categories>SCM Providers</Categories>
    <Properties><Property Id="Microsoft.VisualStudio.Code.Engine" Value="$($manifest.engines.vscode)"/></Properties>
  </Metadata>
  <Installation><InstallationTarget Id="Microsoft.VisualStudio.Code"/></Installation>
  <Dependencies/><Assets><Asset Type="Microsoft.VisualStudio.Code.Manifest" Path="extension/package.json" Addressable="true"/></Assets>
</PackageManifest>
"@
$contentTypes = @'
<?xml version="1.0" encoding="utf-8"?>
<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">
  <Default Extension="vsixmanifest" ContentType="text/xml"/>
  <Default Extension="json" ContentType="application/json"/>
  <Default Extension="cjs" ContentType="application/javascript"/>
  <Default Extension="js" ContentType="application/javascript"/>
  <Default Extension="css" ContentType="text/css"/>
  <Default Extension="html" ContentType="text/html"/>
  <Override PartName="/extension/bin/linux-x64/loomgit-daemon" ContentType="application/octet-stream"/>
  <Default Extension="exe" ContentType="application/octet-stream"/>
</Types>
'@
function Add-VsixText($Archive, $Name, $Body) {
    $writer = [IO.StreamWriter]::new($Archive.CreateEntry($Name).Open(), [Text.UTF8Encoding]::new($false))
    try { $writer.Write($Body) } finally { $writer.Dispose() }
}
function Add-VsixFile($Archive, $Name, $File) {
    [IO.Compression.ZipFileExtensions]::CreateEntryFromFile($Archive, $File, $Name, [IO.Compression.CompressionLevel]::Optimal) | Out-Null
}
try {
    $zip = [IO.Compression.ZipFile]::Open($temp, [IO.Compression.ZipArchiveMode]::Create)
    try {
        Add-VsixText $zip 'extension.vsixmanifest' $xml
        Add-VsixText $zip '[Content_Types].xml' $contentTypes
        Add-VsixText $zip 'extension/package.json' ($manifest | ConvertTo-Json -Depth 15)
        Add-VsixFile $zip 'extension/extension.cjs' (Join-Path $PSScriptRoot 'extension.cjs')
        Add-VsixFile $zip 'extension/editor.cjs' (Join-Path $PSScriptRoot 'editor.cjs')
        Add-VsixFile $zip 'extension/bin/win32-x64/loomgit-daemon.exe' $daemonFile
        foreach ($file in (Get-ChildItem -LiteralPath $webDir -File -Recurse)) {
            $relative = $file.FullName.Substring($webDir.Length + 1).Replace('\','/')
            Add-VsixFile $zip "extension/web/$relative" $file.FullName
        }
    } finally { $zip.Dispose() }
    # Windows ZipArchive marks every entry as DOS. Unix extractors then ignore the executable bits.
    $appendLinux = @"
import pathlib, sys, zipfile
with zipfile.ZipFile(sys.argv[1], 'a') as archive:
    entry = zipfile.ZipInfo('extension/bin/linux-x64/loomgit-daemon')
    entry.create_system = 3
    entry.external_attr = 0o100755 << 16
    archive.writestr(entry, pathlib.Path(sys.argv[2]).read_bytes(), compress_type=zipfile.ZIP_DEFLATED)
"@
    $appendLinux | python -X utf8 - $temp $linuxFile.FullName
    if ($LASTEXITCODE) { throw 'Linux daemon packaging failed' }
    if ([IO.File]::Exists($output)) { [IO.File]::Replace($temp,$output,[System.Management.Automation.Language.NullString]::Value) }
    else { [IO.File]::Move($temp,$output) }
} finally { if ([IO.File]::Exists($temp)) { [IO.File]::Delete($temp) } }
Get-Item -LiteralPath $output | Select-Object FullName,Length,@{Name='SHA256';Expression={(Get-FileHash -LiteralPath $_.FullName).Hash}}
