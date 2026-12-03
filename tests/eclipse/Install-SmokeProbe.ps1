param(
    [Parameter(Mandatory)][string]$Install,
    [Parameter(Mandatory)][string]$ProbeJar,
    [Parameter(Mandatory)][string]$RunDirectory
)
$ErrorActionPreference = 'Stop'
$clone = (Resolve-Path -LiteralPath $Install).Path
$buildRoot = [IO.Path]::GetFullPath((Join-Path $env:LOCALAPPDATA 'LoomGitBuild')) + '\'
if (!$clone.StartsWith($buildRoot,[StringComparison]::OrdinalIgnoreCase)) { throw 'Use the disposable copy of the vendor product.' }
# A provisioned private clone can be reused without another p2 transaction.
$installedProbe = Join-Path $clone 'plugins\com.loomgit.eclipse.smoke_0.6.1.jar'
$bundles = Join-Path $clone 'configuration\org.eclipse.equinox.simpleconfigurator\bundles.info'
if ((Test-Path -LiteralPath $installedProbe) -and (Select-String -LiteralPath $bundles -Pattern '^com\.loomgit\.eclipse\.smoke,' -Quiet)) {
    Copy-Item -LiteralPath $ProbeJar -Destination $installedProbe -Force
    return
}
$source = Join-Path $RunDirectory 'probe-source'
$repo = Join-Path $RunDirectory 'probe-site'
New-Item -ItemType Directory -Force "$source\plugins",$repo | Out-Null
Copy-Item -LiteralPath $ProbeJar -Destination "$source\plugins"
$profile = (Select-String -LiteralPath "$clone\configuration\config.ini" -Pattern '^eclipse\.p2\.profile=(.+)$').Matches.Groups[1].Value.Trim()
if (!$profile) { throw 'Cannot identify the vendor p2 profile.' }
$launcher = (Get-ChildItem "$clone\plugins\org.eclipse.equinox.launcher_*.jar" | Select-Object -First 1).FullName
$common = @("-Duser.home=$RunDirectory\p2-home",'-jar',$launcher,'-nosplash','-install',$clone,'-configuration',"$clone\configuration")
$uri = ([uri]$repo).AbsoluteUri
& java @common -application org.eclipse.equinox.p2.publisher.FeaturesAndBundlesPublisher -source $source -metadataRepository $uri -artifactRepository $uri -publishArtifacts -compress *> "$RunDirectory\probe-publish.log"
if ($LASTEXITCODE) { throw "Cannot publish probe. Inspect $RunDirectory\probe-publish.log" }
& java @common -application org.eclipse.equinox.p2.director -repository $uri -destination $clone -bundlepool $clone -profile $profile -roaming -installIU com.loomgit.eclipse.smoke -consolelog *> "$RunDirectory\probe-install.log"
if ($LASTEXITCODE) { throw "Cannot provision probe. Inspect $RunDirectory\probe-install.log" }
if ((Get-FileHash -LiteralPath $installedProbe).Hash -ne (Get-FileHash -LiteralPath $ProbeJar).Hash) {
    throw 'Installed test bundle differs from the compiled probe.'
}
