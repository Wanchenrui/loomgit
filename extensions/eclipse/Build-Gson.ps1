param([Parameter(Mandatory)][string]$BuildRoot)
$ErrorActionPreference = 'Stop'
$cache = Join-Path $BuildRoot 'eclipse-gson-2.10.1'
$classes = Join-Path $cache ([guid]::NewGuid().ToString('N'))
New-Item -Force -ItemType Directory $cache | Out-Null
function Get-VerifiedFile($Name, $Url, $Sha256) {
    $file = Join-Path $cache $Name
    if (!(Test-Path -LiteralPath $file) -or (Get-FileHash -LiteralPath $file).Hash -ne $Sha256) {
        & curl.exe --fail --silent --show-error --location --retry 3 --output $file $Url
        if ($LASTEXITCODE -or (Get-FileHash -LiteralPath $file).Hash -ne $Sha256) { throw "Invalid $Name" }
    }
    return $file
}
$source = Get-VerifiedFile 'gson-2.10.1-sources.jar' 'https://repo.maven.apache.org/maven2/com/google/code/gson/gson/2.10.1/gson-2.10.1-sources.jar' 'eee1cc5c1f4267ee194cc245777e68084738ef390acd763354ce0ff6bfb7bcc1'
$license = Get-VerifiedFile 'LICENSE' 'https://raw.githubusercontent.com/google/gson/gson-parent-2.10.1/LICENSE' 'cfc7749b96f63bd31c3c42b5c471bf756814053e847c10f3eb003417bc523d30'
& java "$PSScriptRoot\CompileGson.java" $source $classes
if ($LASTEXITCODE) { throw 'Java 11 Gson compilation failed' }
$bin = Join-Path $PSScriptRoot 'com.loomgit.eclipse.core\bin'
New-Item -Force -ItemType Directory $bin | Out-Null
& jar --create --file "$bin\gson.jar" --date=2023-01-06T00:00:00Z -C $classes com -C $cache LICENSE
if ($LASTEXITCODE) { throw 'Java 11 Gson packaging failed' }
