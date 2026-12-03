param(
    [Parameter(Mandatory)][string]$Report,
    [Parameter(Mandatory)][string[]]$NodeArgs
)
$ErrorActionPreference = 'Stop'
$name = 'LoomGit-offline-' + [guid]::NewGuid().ToString('N')
$trace = Join-Path ([IO.Path]::GetTempPath()) ($name + '.etl')
$kernelProcess = 'Microsoft-Windows-Kernel-Process'
$kernelNetwork = 'Microsoft-Windows-Kernel-Network'
# Event versions differ across Windows releases (v3 inserts sequence numbers).
# Resolve field indices from the installed provider manifests once per version.
$layouts = @{}
foreach ($provider in @($kernelProcess, $kernelNetwork)) {
    foreach ($event in (Get-WinEvent -ListProvider $provider).Events) {
        $wanted = if ($provider -eq $kernelProcess) { @(1,2) } else { @(10,12,26,28,42,58) }
        if ($event.Id -notin $wanted) { continue }
        $fields = @{}
        $nodes = ([xml]$event.Template).SelectNodes("//*[local-name()='data']")
        for ($i = 0; $i -lt $nodes.Count; $i++) { $fields[$nodes[$i].GetAttribute('name')] = $i }
        $layouts["$provider/$($event.Id)/$($event.Version)"] = $fields
    }
}
$providers = Join-Path $PSScriptRoot 'verify-offline-windows.providers'
$capture = & logman create trace $name -ets -o $trace -pf $providers
if ($LASTEXITCODE) { throw "Could not start kernel process and network tracing. $capture" }
try {
    # A child-process loopback packet proves both providers are recording.
    $probe = & node -e "const d=require('node:dgram').createSocket('udp4'); d.send('probe',9,'127.0.0.1',()=>{console.log(process.pid);d.close()})"
    if ($LASTEXITCODE) { throw 'Loopback probe failed' }
    $probeId = [uint32]$probe
    & node @NodeArgs
    $testExit = $LASTEXITCODE
} finally {
    & logman stop $name -ets | Out-Null
    if ($LASTEXITCODE) { throw 'Could not flush the kernel trace' }
}
$members = [Collections.Generic.HashSet[uint32]]::new()
[void]$members.Add($PID)
$external = [Collections.Generic.HashSet[string]]::new()
$loopback = 0
$probeEvents = 0
$daemonStarts = 0
$childStarts = 0
$daemonFile = [IO.Path]::GetFileName($env:LOOMGIT_DAEMON)
$externalCount = 0
try {
    Get-WinEvent -Oldest -Path $trace | ForEach-Object {
        if ($_.ProviderName -eq $kernelProcess -and $_.Id -in 1,2) {
            $layout = $layouts["$($_.ProviderName)/$($_.Id)/$($_.Version)"]
            if ($null -eq $layout -or !$layout.ContainsKey('ProcessID')) { throw "Unknown process event layout $($_.Id)/$($_.Version)" }
            $processId = [uint32]$_.Properties[$layout.ProcessID].Value
            if ($_.Id -eq 1 -and $members.Contains([uint32]$_.Properties[$layout.ParentProcessID].Value)) {
                [void]$members.Add($processId)
                $childStarts++
                if ([IO.Path]::GetFileName([string]$_.Properties[$layout.ImageName].Value) -eq $daemonFile) { $daemonStarts++ }
            } else {
                [void]$members.Remove($processId)
            }
        } elseif ($_.ProviderName -eq $kernelNetwork -and $_.Id -in 10,12,26,28,42,58) {
            $layout = $layouts["$($_.ProviderName)/$($_.Id)/$($_.Version)"]
            if ($null -eq $layout -or !$layout.ContainsKey('daddr')) { throw "Unknown network event layout $($_.Id)/$($_.Version)" }
            $owner = [uint32]$_.Properties[$layout.PID].Value
            if (!$members.Contains($owner)) { return }
            $value = $_.Properties[$layout.daddr].Value
            $ip = if ($value -is [byte[]]) { [Net.IPAddress]::new([byte[]]$value) }
                elseif ($value -is [uint32]) { [Net.IPAddress]::new([long]$value) }
                else { [Net.IPAddress]::Parse([string]$value) }
            if ($ip.IsIPv4MappedToIPv6) { $ip = $ip.MapToIPv4() }
            if ([Net.IPAddress]::IsLoopback($ip)) {
                $loopback++
                if ($owner -eq $probeId) { $probeEvents++ }
            }
            else { $externalCount++; [void]$external.Add($ip.ToString()) }
        }
    }
} finally {
    Remove-Item -LiteralPath $trace -ErrorAction SilentlyContinue
}
[ordered]@{command = @('node') + $NodeArgs; exitCode = $testExit; loopbackEvents = $loopback
    daemonSha256 = (Get-FileHash -LiteralPath $env:LOOMGIT_DAEMON).Hash.ToLowerInvariant()
    tracedChildStarts = $childStarts; daemonStarts = $daemonStarts; controlLoopbackEvents = $probeEvents
    externalEvents = $externalCount; externalAddresses = @($external)} |
    ConvertTo-Json | Set-Content -LiteralPath $Report -Encoding utf8
if (!$probeEvents) { throw 'The trace missed the positive control process or its loopback packet' }
if (!$daemonStarts) { throw 'The trace missed the tested daemon process' }
if ($externalCount) { throw "Observed $externalCount external network events" }
exit $testExit
