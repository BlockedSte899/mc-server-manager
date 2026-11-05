# CI-only, silent native NSIS logic test; NOT maintenance-page/UI acceptance.
# Uses only a GUID-owned staging directory and a non-application HKCU test key.
$ErrorActionPreference = 'Stop'
if ($env:GITHUB_ACTIONS -ne 'true' -or $env:RUNNER_OS -ne 'Windows' -or $env:RUNNER_ENVIRONMENT -ne 'github-hosted') {
    throw 'Refusing installer harness outside a fresh GitHub-hosted Windows runner'
}
$root = [IO.Path]::GetFullPath((Join-Path $PSScriptRoot '..'))
$id = [Guid]::NewGuid().ToString('N')
$stage = [IO.Path]::GetFullPath((Join-Path $root ".opencode/tmp/windows-upgrade-guard/$id"))
$testKey = "Software\MCServerManager-InstallerTests\$id"
$registryPath = "HKCU:\$testKey"
if ((Test-Path -LiteralPath $stage) -or (Test-Path -LiteralPath $registryPath)) { throw 'Harness ownership collision' }
if ($stage.Contains('$') -or $stage.Contains('"')) { throw 'Unsupported NSIS literal in CI workspace path' }
New-Item -ItemType Directory -Path $stage | Out-Null

function Get-GuardLogSummary([string]$File, [string]$Encoding = 'Unicode') {
    if (-not (Test-Path -LiteralPath $File -PathType Leaf)) { return '[not produced]' }
    # Only fixed GUID-owned diagnostic files, never arbitrary registry/env/files.
    $text = (Get-Content -LiteralPath $File -Tail 12 -Encoding $Encoding) -join ' | '
    if ($text.Length -gt 2000) { $text = $text.Substring($text.Length - 2000) }
    return $text
}
function Throw-GuardFailure([string]$Reason) {
    if ($Reason.Length -gt 500) { $Reason = $Reason.Substring(0, 500) }
    $result = Get-GuardLogSummary (Join-Path $stage 'result.log')
    $child = Get-GuardLogSummary (Join-Path $stage 'child.log')
    $compilerLog = Get-GuardLogSummary (Join-Path $stage 'compiler.log') 'UTF8'
    $detail = "Native NSIS guard: $Reason; result: $result; child: $child; compiler: $compilerLog"
    # Make actual/expected/phase available in public check annotations as well
    # as private job output; escape workflow command data, not the assertions.
    $annotation = $detail.Replace('%', '%25').Replace("`r", '%0D').Replace("`n", '%0A')
    Write-Host "::error title=Native NSIS guard::$annotation"
    throw $detail
}

Push-Location $stage
try {
    # Same URL/SHA1 as cargo-packager 0.11.8 src/package/nsis/mod.rs (nsis.rs
    # in the upstream source cache). No Rust build/global tool or PATH install.
    $nsisUrl = 'https://github.com/tauri-apps/binary-releases/releases/download/nsis-3.9/nsis-3.09.zip'
    $nsisSha1 = '586855a743a6e0ade203d8758af303a48ee0716b'
    $archive = Join-Path $stage 'nsis-3.09.zip'
    $tools = Join-Path $stage 'tools'
    Invoke-WebRequest -Uri $nsisUrl -OutFile $archive
    $actualHash = (Get-FileHash -LiteralPath $archive -Algorithm SHA1).Hash.ToLowerInvariant()
    if ($actualHash -ne $nsisSha1) { Throw-GuardFailure 'Pinned NSIS archive SHA1 mismatch; not extracted' }
    if (Test-Path -LiteralPath $tools) { Throw-GuardFailure 'Tool extraction directory already exists' }
    # Validate entry containment even for this verified, pinned archive.
    $zip = [IO.Compression.ZipFile]::OpenRead($archive)
    try {
        $prefix = $tools + [IO.Path]::DirectorySeparatorChar
        foreach ($entry in $zip.Entries) {
            $entryPath = [IO.Path]::GetFullPath((Join-Path $tools $entry.FullName))
            if (-not $entryPath.StartsWith($prefix, [StringComparison]::OrdinalIgnoreCase)) {
                Throw-GuardFailure 'NSIS archive entry escaped owned tool directory'
            }
        }
    } finally { $zip.Dispose() }
    Expand-Archive -LiteralPath $archive -DestinationPath $tools
    # Keep makensis next to its own Include/Stubs tree (automatic NSISDIR).
    $compiler = Join-Path $tools 'nsis-3.09/makensis.exe'
    if (-not (Test-Path -LiteralPath $compiler -PathType Leaf)) { Throw-GuardFailure 'Pinned makensis missing from archive' }

    $template = [IO.File]::ReadAllText((Join-Path $root 'packaging/windows/installer.nsi'))
    $begin = '; BEGIN MCSM_UPGRADE_GUARD'
    $end = '; END MCSM_UPGRADE_GUARD'
    $start = $template.IndexOf($begin, [StringComparison]::Ordinal)
    $finish = $template.IndexOf($end, [StringComparison]::Ordinal)
    if ($start -lt 0 -or $finish -le $start -or $template.LastIndexOf($begin, [StringComparison]::Ordinal) -ne $start) {
        Throw-GuardFailure 'Production guard markers are missing or ambiguous'
    }
    # Extract production code, NOT an independently reimplemented resolver.
    [IO.File]::WriteAllText((Join-Path $stage 'upgrade-guard.nsh'), $template.Substring($start, $finish - $start), [Text.Encoding]::Unicode)
    $harness = [IO.File]::ReadAllText((Join-Path $root 'packaging/windows/tests/upgrade-guard.nsi'))
    [IO.File]::WriteAllText((Join-Path $stage 'test.nsi'), $harness, [Text.Encoding]::Unicode)
    $compileLog = Join-Path $stage 'compiler.log'
    & $compiler /V3 "/DTESTKEY=$testKey" "/DSTAGEDIR=$stage" test.nsi > $compileLog 2>&1
    if ($LASTEXITCODE -ne 0) { Throw-GuardFailure "Harness compilation failed ($LASTEXITCODE)" }
    $process = Start-Process (Join-Path $stage 'upgrade-guard-test.exe') -ArgumentList '/S' -PassThru
    if (-not $process.WaitForExit(60000)) {
        # Only this owned test process, never a name-based process kill.
        $process.Kill($true)
        $process.WaitForExit()
        Throw-GuardFailure 'Harness timed out (only owned process tree terminated)'
    }
    $process.Refresh()
    $log = Join-Path $stage 'result.log'
    if (Test-Path -LiteralPath $log) { Get-Content -LiteralPath $log -Encoding Unicode }
    if ($process.ExitCode -ne 0) {
        # Exit 40 identifies a result.log open failure even if no log exists.
        Throw-GuardFailure "Harness failed ($($process.ExitCode)); setup code 40 means result.log open failed"
    }
    if (-not (Test-Path -LiteralPath $log) -or -not ((Get-Content -LiteralPath $log -Raw -Encoding Unicode) -match '(?m)^PASS isolated NSIS resolver/invocation; UI NOT TESTED\r?$')) {
        Throw-GuardFailure 'Missing native guard PASS marker'
    }
    $canary = Join-Path $stage 'Старая версия с пробелами/settings-canary.txt'
    if ((Get-Content -LiteralPath $canary -Raw) -ne 'keep-user-data') { Throw-GuardFailure 'Test data canary changed' }
} catch {
    if ($_.Exception.Message.StartsWith('Native NSIS guard:')) { throw }
    Throw-GuardFailure $_.Exception.Message
} finally {
    Pop-Location
    # Exact GUID-owned non-app key only. Never touch installed app/HKLM state.
    if (Test-Path -LiteralPath $registryPath) { Remove-Item -LiteralPath $registryPath -Recurse -Force }
}
