[CmdletBinding()]
param(
    [Parameter(Mandatory)] [string] $Executable,
    [string] $RepoPath = (Join-Path $PSScriptRoot '../app'),
    [ValidateRange(1,100)] [int] $Samples = 3,
    [string] $Report,
    [ValidateSet('Native','Legacy','Idle','Browse','Invalid')] [string] $Mode = 'Native'
)
$ErrorActionPreference = 'Stop'
$exe = (Resolve-Path -LiteralPath $Executable).Path
$repo = (Resolve-Path -LiteralPath $RepoPath).Path
# The legacy app can be its own checkout or a subdirectory of a release checkout.
$gitRoot = & git -C $repo rev-parse --show-toplevel
if ($LASTEXITCODE) { throw "Not a Git worktree: $repo" }
$repo = [IO.Path]::GetFullPath($gitRoot)
if (-not ('LoomGitProbe' -as [type])) {
    Add-Type -TypeDefinition @"
using System;
using System.Runtime.InteropServices;
public static class LoomGitProbe {
    [DllImport("user32", CharSet=CharSet.Unicode)] static extern IntPtr FindWindowEx(IntPtr parent, IntPtr after, string cls, string title);
    [DllImport("user32")] static extern uint GetWindowThreadProcessId(IntPtr h, out uint pid);
    [DllImport("user32")] static extern IntPtr GetDlgItem(IntPtr h, int id);
    [DllImport("user32")] static extern bool IsWindowVisible(IntPtr h);
    [DllImport("user32")] static extern bool IsWindowEnabled(IntPtr h);
    [DllImport("user32", CharSet=CharSet.Unicode)] static extern IntPtr SendMessageTimeout(IntPtr h, uint m, IntPtr w, string text, uint flags, uint timeout, out IntPtr result);
    [DllImport("user32")] static extern bool PostMessage(IntPtr h, uint m, IntPtr w, IntPtr l);
    public static IntPtr Picker(uint pid) {
        IntPtr h = IntPtr.Zero;
        while ((h = FindWindowEx(IntPtr.Zero, h, "#32770", null)) != IntPtr.Zero) {
            uint owner; GetWindowThreadProcessId(h, out owner);
            if (owner != pid) continue;
            IntPtr edit = GetDlgItem(h, 202), browse = GetDlgItem(h, 203), ack;
            if (IsWindowVisible(h) && IsWindowVisible(edit) && IsWindowEnabled(edit)
                && IsWindowVisible(browse) && IsWindowEnabled(browse)
                && SendMessageTimeout(h, 0, IntPtr.Zero, null, 2, 100, out ack) != IntPtr.Zero) return h;
        }
        return IntPtr.Zero;
    }
    [DllImport("user32")] static extern IntPtr GetWindow(IntPtr h, uint command);
    public static IntPtr FolderDialog(IntPtr picker, uint pid) {
        IntPtr h = IntPtr.Zero;
        while ((h = FindWindowEx(IntPtr.Zero, h, "#32770", null)) != IntPtr.Zero) {
            uint owner; GetWindowThreadProcessId(h, out owner);
            if (owner == pid && GetWindow(h, 4) == picker && IsWindowVisible(h)) return h;
        }
        return IntPtr.Zero;
    }
    public static void Browse(IntPtr h) { PostMessage(GetDlgItem(h, 203), 245, IntPtr.Zero, IntPtr.Zero); }
    public static void CancelFolder(IntPtr h) { PostMessage(h, 16, IntPtr.Zero, IntPtr.Zero); }
    public static void TypePath(IntPtr h, string path) {
        IntPtr ack;
        if (SendMessageTimeout(GetDlgItem(h, 202), 12, IntPtr.Zero, path, 2, 1000, out ack) == IntPtr.Zero
            || ack == IntPtr.Zero || !IsWindowEnabled(GetDlgItem(h, 1))) throw new Exception("Path input failed");
    }
    public static void Submit(IntPtr h) {
        if (!PostMessage(GetDlgItem(h, 1), 245, IntPtr.Zero, IntPtr.Zero)) throw new Exception("Open button failed");
    }
}
"@
}

[void][LoomGitProbe]::Picker($PID)
$results = @()
for ($i = 0; $i -lt $Samples; $i++) {
    $tempRoot = (Get-Item -LiteralPath ([IO.Path]::GetTempPath())).FullName
    $profile = Join-Path $tempRoot ('loomgit-cold-' + [guid]::NewGuid().ToString('N'))
    [IO.Directory]::CreateDirectory($profile) | Out-Null
    $listener = [Net.Sockets.TcpListener]::new([Net.IPAddress]::Loopback, 0)
    $listener.Start()
    $port = $listener.LocalEndpoint.Port
    $listener.Stop()
    $info = [Diagnostics.ProcessStartInfo]::new($exe)
    $info.WorkingDirectory = (Split-Path -Parent $exe)
    $info.UseShellExecute = $false
    $info.RedirectStandardError = $true
    $info.Environment['WEBVIEW2_USER_DATA_FOLDER'] = $profile
    $info.Environment['LOOMGIT_STATE_DIR'] = Join-Path $profile 'loomgit-state'
    $info.Environment['WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS'] = "--remote-debugging-port=$port --remote-debugging-address=127.0.0.1"
    $info.Environment['LOOMGIT_TRACE_STARTUP'] = '1'
    $app = [Diagnostics.Process]::new()
    $app.StartInfo = $info
    try {
        $epoch = [DateTimeOffset]::UtcNow.ToUnixTimeMilliseconds()
        $timer = [Diagnostics.Stopwatch]::StartNew()
        [void]$app.Start()
        $spawnMs = [math]::Round($timer.Elapsed.TotalMilliseconds, 2)
        $selector = $null
        if ($Mode -ne 'Legacy') {
            do {
                $picker = [LoomGitProbe]::Picker($app.Id)
                if ($picker -ne [IntPtr]::Zero) { break }
                if ($app.HasExited -or $timer.Elapsed.TotalSeconds -gt 12) { throw 'Native picker did not become interactive' }
                [Threading.Thread]::Sleep(2)
            } while ($true)
            $selector = [math]::Round($timer.Elapsed.TotalMilliseconds, 2)
            if ($Mode -in 'Native', 'Browse', 'Invalid') {
                $typed = if ($Mode -eq 'Invalid') { Join-Path $profile 'missing-repo' } else { $repo }
                [LoomGitProbe]::TypePath($picker, $typed)
                if ($Mode -eq 'Browse') {
                    [LoomGitProbe]::Browse($picker)
                    do {
                        $folder = [LoomGitProbe]::FolderDialog($picker, $app.Id)
                        if ($timer.Elapsed.TotalSeconds -gt 15) { throw 'Folder dialog did not open' }
                        if ($folder -eq [IntPtr]::Zero) { [Threading.Thread]::Sleep(10) }
                    } until ($folder -ne [IntPtr]::Zero)
                    & node (Join-Path $PSScriptRoot 'desktop-page.cjs') $port $repo Ready $epoch
                    if ($LASTEXITCODE) { throw 'React did not mount while folder selection was active' }
                    [LoomGitProbe]::CancelFolder($folder)
                    do {
                        if ($timer.Elapsed.TotalSeconds -gt 35) { throw 'Folder dialog did not close' }
                        [Threading.Thread]::Sleep(10)
                    } until ([LoomGitProbe]::FolderDialog($picker, $app.Id) -eq [IntPtr]::Zero)
                }
                [LoomGitProbe]::Submit($picker)
            }
        }
        $page = & node (Join-Path $PSScriptRoot 'desktop-page.cjs') $port $repo $Mode $epoch
        if ($LASTEXITCODE) { throw 'WebView verification failed' }
        $page = $page | ConvertFrom-Json
        if ($Mode -eq 'Legacy') { $selector = $page.observedReactMs }
    } catch {
        Write-Warning "Sample $($i + 1) failed after $([int]$timer.Elapsed.TotalMilliseconds) ms. $($_.Exception.Message)"
        throw
    } finally {
        $trace = $app.StandardError.ReadToEndAsync()
        if (!$app.WaitForExit(3000)) {
            $app.Refresh()
            [void]$app.CloseMainWindow()
            if (!$app.WaitForExit(15000)) {
                throw "Test process $($app.Id) did not close. Selector $selector ms, page $($page | ConvertTo-Json -Compress)"
            }
        }
        $stages = $trace.GetAwaiter().GetResult() -split '\r?\n' | Where-Object { $_ -like 'loomgit.startup *' }
        $app.Dispose()
        $resolved = (Resolve-Path -LiteralPath $profile).Path
        if ((Split-Path -Parent $resolved).TrimEnd('\') -ne $tempRoot.TrimEnd('\') -or
            (Split-Path -Leaf $resolved) -notmatch '^loomgit-cold-[0-9a-f]{32}$') { throw 'Unexpected benchmark profile path' }
        $deadline = [DateTime]::UtcNow.AddSeconds(45)
        do {
            $children = @(Get-CimInstance Win32_Process -Filter "Name = 'msedgewebview2.exe' OR Name LIKE '%crashpad%.exe'" |
                Where-Object { $_.CommandLine -and $_.CommandLine.IndexOf($resolved, [StringComparison]::OrdinalIgnoreCase) -ge 0 })
            if (!$children.Count) { break }
            if ([DateTime]::UtcNow -ge $deadline) { throw "WebView2 did not release benchmark profile $resolved" }
            Start-Sleep -Milliseconds 100
        } while ($true)
        for ($attempt = 0; $attempt -lt 30; $attempt++) {
            try { Remove-Item -LiteralPath $resolved -Recurse -Force; break }
            catch { if ($attempt -eq 29) { throw }; Start-Sleep -Milliseconds 150 }
        }
    }
    $results += [ordered]@{ sample = $i + 1; processStartedMs = $spawnMs; selectorMs = $selector; page = $page; stages = @($stages) }
    if ($Report) {
        [ordered]@{ mode = $Mode; executable = $exe; requestedSamples = $Samples; results = $results } |
            ConvertTo-Json -Depth 5 | Set-Content -Encoding utf8 -LiteralPath $Report
    }
}
[ordered]@{ mode = $Mode; executable = $exe; results = $results } | ConvertTo-Json -Depth 5
