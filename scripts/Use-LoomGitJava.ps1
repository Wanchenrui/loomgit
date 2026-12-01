# Dot-source to use the private build tools. The first run installs the pinned archives.
$loomBuild = Join-Path $env:LOCALAPPDATA 'LoomGitBuild'
function Install-LoomJavaArchive($Name, $Directory, $File, $Uri, $HashAlgorithm, $Digest) {
    $destination = Join-Path $loomBuild $Directory
    if (Test-Path -LiteralPath (Join-Path $destination $File)) { return $destination }
    $archive = Join-Path $loomBuild "$Name.zip"
    New-Item -ItemType Directory -Force -Path $destination | Out-Null
    if (!(Test-Path -LiteralPath $archive) -or (Get-FileHash -LiteralPath $archive -Algorithm $HashAlgorithm).Hash -ne $Digest) {
        & curl.exe --fail --silent --show-error --location --retry 3 --output $archive $Uri
        if ($LASTEXITCODE -ne 0) { throw "Download failed: $Name" }
    }
    if ((Get-FileHash -LiteralPath $archive -Algorithm $HashAlgorithm).Hash -ne $Digest) { throw "Checksum mismatch: $Name" }
    & tar.exe -xf $archive --strip-components 1 -C $destination
    if ($LASTEXITCODE -ne 0 -or !(Test-Path -LiteralPath (Join-Path $destination $File))) { throw "Extraction failed: $Name" }
    return $destination
}
$env:JAVA_HOME = Install-LoomJavaArchive 'jdk' 'java' 'bin\javac.exe' 'https://github.com/adoptium/temurin21-binaries/releases/download/jdk-21.0.13.1%2B2/OpenJDK21U-jdk_x64_windows_hotspot_21.0.13.1_2.zip' SHA256 'bbebea1469996b276683c9299c227b294f85c847039c82633218186a4ad4fbf2'
$env:MAVEN_HOME = Install-LoomJavaArchive 'maven' 'maven' 'bin\mvn.cmd' 'https://repo.maven.apache.org/maven2/org/apache/maven/apache-maven/3.9.9/apache-maven-3.9.9-bin.zip' SHA512 '8beac8d11ef208f1e2a8df0682b9448a9a363d2ad13ca74af43705549e72e74c9378823bf689287801cbbfc2f6ea9596201d19ccacfdfb682ee8a2ff4c4418ba'
$env:MAVEN_OPTS = "$env:MAVEN_OPTS `"-Dmaven.repo.local=$loomBuild\m2`""
$env:Path = "$env:JAVA_HOME\bin;$env:MAVEN_HOME\bin;$env:Path"
