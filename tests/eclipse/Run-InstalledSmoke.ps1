param(
    [Parameter(Mandatory)][string]$Install,
    [Parameter(Mandatory)][ValidateSet('egit','cdt')][string]$Target,
    [Parameter(Mandatory)][string]$RunDirectory,
    [string]$ProductLauncher,
    [switch]$ProvisionProbe,
    [switch]$ReuseConfiguration,
    [switch]$DockedRuntime,
    [string]$EdgeDataDirectory,
    [string]$FixedRuntime,
    [switch]$CdtEditor
)
$ErrorActionPreference = 'Stop'
$workspaceRoot = Split-Path (Split-Path $PSScriptRoot)
. "$workspaceRoot\scripts\Use-LoomGitJava.ps1"
$installPath = (Resolve-Path -LiteralPath $Install).Path
$privateRoot = [IO.Path]::GetFullPath((Join-Path $env:LOCALAPPDATA 'LoomGitBuild')) + '\'
if (!$installPath.StartsWith($privateRoot,[StringComparison]::OrdinalIgnoreCase)) { throw 'Use a disposable Eclipse installation under LoomGitBuild.' }
if (Test-Path -LiteralPath $RunDirectory) { throw 'Choose a new run directory for a clean workspace.' }
$run = [IO.Path]::GetFullPath($RunDirectory)
$repo = Join-Path $run 'workspace\probe'
$classes = Join-Path $run 'classes'
New-Item -ItemType Directory -Force $repo,$classes | Out-Null
# Fresh vendor workspaces may start with an interactive welcome page before the probe activates.
$uiPrefs = Join-Path $run 'workspace\.metadata\.plugins\org.eclipse.core.runtime\.settings'
New-Item -ItemType Directory -Force $uiPrefs | Out-Null
[IO.File]::WriteAllLines((Join-Path $uiPrefs 'org.eclipse.ui.prefs'), @('eclipse.preferences.version=1','showIntro=false','windows.defender.startup.check.skip=true'), [Text.UTF8Encoding]::new($false))
$probe = Join-Path $PSScriptRoot 'smoke'
$bundleIds = @('org.eclipse.osgi','org.eclipse.core.resources','org.eclipse.core.runtime','org.eclipse.core.jobs','org.eclipse.core.commands','org.eclipse.core.expressions','org.eclipse.equinox.common','org.eclipse.equinox.preferences','org.osgi.service.prefs','org.eclipse.ui','org.eclipse.ui.ide','org.eclipse.ui.workbench','org.eclipse.ui.workbench.texteditor','org.eclipse.jface','org.eclipse.jface.text','org.eclipse.text','org.eclipse.swt','org.eclipse.swt.win32.win32.x86_64')
$sources = @("$probe\src\com\loomgit\eclipse\smoke\Probe.java")
if ($CdtEditor) {
    $bundleIds += 'org.eclipse.cdt.core'
    $sources += (Join-Path $PSScriptRoot 'cdt\CdtFixture.java')
}
$cp = ($bundleIds | ForEach-Object { Get-ChildItem "$installPath\plugins\${_}_*.jar" | Select-Object -First 1 -ExpandProperty FullName }) -join ';'
& javac --release 11 -encoding UTF-8 -d $classes -cp $cp @sources
if ($LASTEXITCODE) { throw 'Smoke probe compilation failed' }
$fixture = [Text.UTF8Encoding]::new($false)
function Invoke-ProbeGit {
    & git -C $repo @args
    if ($LASTEXITCODE) { throw "Git fixture failed: $args" }
}
Invoke-ProbeGit init -q
Invoke-ProbeGit config user.name LoomGit
Invoke-ProbeGit config user.email test@example.invalid
Invoke-ProbeGit config core.autocrlf false
[IO.File]::WriteAllText("$repo\sample.txt","base`n",$fixture)
[IO.File]::WriteAllText("$repo\.gitignore",".project`n.settings/`n.cproject`n",$fixture)
if ($CdtEditor) {
    $source = @('int focus(void) {', '    int offset = 0; /* 织仓测试 */')
    $source += 1..52 | ForEach-Object { "    offset += $_;" }
    $source += @('    return offset;', '}')
    [IO.File]::WriteAllLines("$repo\focus.c",$source,[Text.Encoding]::GetEncoding(936))
    Invoke-ProbeGit add focus.c
}
Invoke-ProbeGit add .gitignore sample.txt
Invoke-ProbeGit commit -qm baseline
[IO.File]::WriteAllText("$repo\sample.txt","base`nselected-add`nremaining-add`n",$fixture)
$probeDirectory = if ($ProvisionProbe) { $run } else { Join-Path $installPath 'dropins' }
$probeJar = Join-Path $probeDirectory 'com.loomgit.eclipse.smoke_0.9.0.jar'
& jar --create --file $probeJar --manifest "$probe\META-INF\MANIFEST.MF" -C $probe plugin.xml -C $classes com
if ($LASTEXITCODE) { throw 'Probe bundle packaging failed' }
if ($ProvisionProbe) { & "$PSScriptRoot\Install-SmokeProbe.ps1" -Install $installPath -ProbeJar $probeJar -RunDirectory $run }
$launcher = (Get-ChildItem "$installPath\plugins\org.eclipse.equinox.launcher_*.jar" | Select-Object -First 1).FullName
$result = Join-Path $run 'result.txt'
$log = Join-Path $run 'workbench.log'
$jvm = "$env:JAVA_HOME\bin\java.exe"
# Decline the first-run prompt without adding any Windows Defender exclusions.
# Reuse only the disposable test profile when checking an already provisioned installation.
$edge = "$run\edge"
if ($EdgeDataDirectory) {
    $edge = (Resolve-Path -LiteralPath $EdgeDataDirectory).Path
    if (!$edge.StartsWith($privateRoot,[StringComparison]::OrdinalIgnoreCase)) { throw 'Use a private test browser profile.' }
}
$vmArgs = @("-Dloomgit.smoke.result=$result","-Dloomgit.smoke.egit=$(($Target -eq 'egit').ToString().ToLower())",
    "-Dloomgit.smoke.cdtEditor=$($CdtEditor.IsPresent.ToString().ToLower())","-Dorg.eclipse.swt.browser.EdgeDataDir=$edge")
if ($ProductLauncher -eq 'e2studio.exe') {
    # Use the vendor's offline switches in this disposable launch. Keep Eclipse UI monitoring enabled.
    $index = Join-Path $run 'offline-products.json'
    [IO.File]::WriteAllText($index, '{"featureGroups":[],"products":{}}', $fixture)
    $vmArgs += @('-Drenesas.logging.disableReporting=true',
        "-Dcom.renesas.software.installer.ide.featureinstaller.indexUri=$(([uri]$index).AbsoluteUri)")
}
if ($FixedRuntime) {
    $runtime = (Resolve-Path -LiteralPath $FixedRuntime).Path
    if (!(Test-Path -LiteralPath (Join-Path $runtime 'msedgewebview2.exe') -PathType Leaf)) { throw 'Invalid WebView2 test runtime' }
    $vmArgs += "-Dloomgit.smoke.runtime=$runtime"
}
if ($DockedRuntime) {
    if (!$FixedRuntime) { throw 'Docked runtime verification requires -FixedRuntime.' }
    $vmArgs += '-Dloomgit.smoke.docked=true'
}
$workbenchArgs = @('-install',$installPath,'-configuration',"$installPath\configuration",'-data',"$run\workspace",'-nosplash','-consolelog')
# Keep a fresh workspace in both modes. An installed product can retain its OSGi and native library caches.
if ($ReuseConfiguration) {
    if (!$ProvisionProbe) { throw 'Reusing configuration requires a provisioned probe bundle.' }
} else { $workbenchArgs += '-clean' }
if ($ProductLauncher) {
    $jvm = (Resolve-Path (Join-Path $installPath $ProductLauncher)).Path
    if ([IO.Path]::GetDirectoryName($jvm) -ne $installPath) { throw 'Choose the product launcher in the private installation.' }
    $arguments = $workbenchArgs + @('--launcher.appendVmargs','-vmargs') + $vmArgs
} else { $arguments = $vmArgs + @('-jar',$launcher) + $workbenchArgs }
$previousState = $env:LOOMGIT_STATE_DIR
$env:LOOMGIT_STATE_DIR = Join-Path $run 'state'
# Each run owns its process and its own workspace; keep normal user IDEs separate.
$quoted = ($arguments | ForEach-Object { '"' + $_ + '"' }) -join ' '
$process = $null
try {
    $process = Start-Process -FilePath $jvm -ArgumentList $quoted -WindowStyle Hidden -PassThru -RedirectStandardOutput $log -RedirectStandardError "$run\stderr.log"
    # Rebuilding the p2 cache on first launch can dominate the full integration run.
    $timeoutMinutes = 25
    $until = [DateTime]::UtcNow.AddMinutes($timeoutMinutes)
    $passed = Join-Path $run 'passed'
    $failed = Join-Path $run 'failed'
    $externalCreated = $false
    while (!(Test-Path -LiteralPath $passed) -and !(Test-Path -LiteralPath $failed) -and [DateTime]::UtcNow -lt $until -and !$process.HasExited) {
        if (!$externalCreated -and (Test-Path -LiteralPath (Join-Path $run 'request-external'))) {
            [IO.File]::WriteAllText("$repo\external-refresh.txt","external`n",$fixture)
            if ($CdtEditor) { [IO.File]::WriteAllText("$repo\external-refresh.c","/* external resource */`n",$fixture) }
            $externalCreated = $true
        }
        Start-Sleep -Milliseconds 250
    }
    Select-String -LiteralPath $log -Pattern '^LOOMGIT_SMOKE ' | ForEach-Object { $_.Line }
    if (Test-Path -LiteralPath $failed) { throw "UI smoke failed: $result" }
    if (!(Test-Path -LiteralPath $passed)) { throw "Probe did not complete. Inspect $run" }
    if (!$process.WaitForExit(60000)) { throw 'The test host did not finish shutting down.' }
    if ($ReuseConfiguration -and !(Select-String -LiteralPath $log -SimpleMatch 'LOOMGIT_SMOKE Workbench acknowledged worktree removal' -Quiet)) {
        throw 'The installed IDE loaded a stale smoke probe.'
    }
    $logs = @($log, "$run\stderr.log", "$run\workspace\.metadata\.log") | Where-Object { Test-Path -LiteralPath $_ }
    if (Select-String -LiteralPath $logs -Pattern 'UI freeze' -Quiet) { throw "UI freeze reported in $run" }
} finally {
    $env:LOOMGIT_STATE_DIR = $previousState
    if ($process -and !$process.HasExited -and !$process.WaitForExit(10000)) { $process.Kill() }
}
