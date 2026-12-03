param(
    [Parameter(Mandatory)][string]$Report,
    [Parameter(Mandatory)][string[]]$NodeArgs
)
$ErrorActionPreference = 'Stop'
$name = 'LoomGit-offline-' + [guid]::NewGuid().ToString('N')
$trace = Join-Path ([IO.Path]::GetTempPath()) ($name + '.etl')
$kernelProcess = 'Microsoft-Windows-Kernel-Process'
$kernelNetwork = 'Microsoft-Windows-Kernel-Network'
$capture = & logman create trace $name -ets -o $trace -p $kernelProcess 0x10 5 -p $kernelNetwork 0xffffffffffffffff 5
if ($LASTEXITCODE) { throw "Could not start kernel process and network tracing. $capture" }
try {
    # A child-process loopback packet proves both providers are recording.
    & node -e "const d=require('node:dgram').createSocket('udp4'); d.send('probe',9,'127.0.0.1',()=>d.close())"
    if ($LASTEXITCODE) { throw 'Loopback probe failed' }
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
$externalCount = 0
try {
    Get-WinEvent -Oldest -Path $trace | ForEach-Object {
        if ($_.ProviderName -eq $kernelProcess -and $_.Id -in 1,2) {
            $processId = [uint32]$_.Properties[0].Value
            if ($_.Id -eq 1 -and $members.Contains([uint32]$_.Properties[2].Value)) {
                [void]$members.Add($processId)
            } else {
                [void]$members.Remove($processId)
            }
        } elseif ($_.ProviderName -eq $kernelNetwork -and $_.Id -in 10,12,26,28,42,58 -and
                $members.Contains([uint32]$_.Properties[0].Value)) {
            $value = $_.Properties[2].Value
            $ip = if ($value -is [byte[]]) { [Net.IPAddress]::new([byte[]]$value) }
                elseif ($value -is [uint32]) { [Net.IPAddress]::new([long]$value) }
                else { [Net.IPAddress]::Parse([string]$value) }
            if ($ip.IsIPv4MappedToIPv6) { $ip = $ip.MapToIPv4() }
            if ([Net.IPAddress]::IsLoopback($ip)) { $loopback++ }
            else { $externalCount++; [void]$external.Add($ip.ToString()) }
        }
    }
} finally {
    Remove-Item -LiteralPath $trace -ErrorAction SilentlyContinue
}
[ordered]@{command = @('node') + $NodeArgs; exitCode = $testExit; loopbackEvents = $loopback
    externalEvents = $externalCount; externalAddresses = @($external)} |
    ConvertTo-Json | Set-Content -LiteralPath $Report -Encoding utf8
if (!$loopback) { throw 'The trace missed its loopback control packet' }
if ($externalCount) { throw "Observed $externalCount external network events" }
exit $testExit
