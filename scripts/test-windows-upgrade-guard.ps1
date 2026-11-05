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
# cargo-packager 0.11.8 Context::tools_path = dirs::cache_dir()/.cargo-packager.
$compiler = Join-Path $env:LOCALAPPDATA '.cargo-packager/NSIS/makensis.exe'
if (-not (Test-Path -LiteralPath $compiler -PathType Leaf)) { throw 'Pinned packager NSIS compiler not found; package first' }
if ((Test-Path -LiteralPath $stage) -or (Test-Path -LiteralPath $registryPath)) { throw 'Harness ownership collision' }
if ($stage.Contains('$') -or $stage.Contains('"')) { throw 'Unsupported NSIS literal in CI workspace path' }
New-Item -ItemType Directory -Path $stage | Out-Null
$template = [IO.File]::ReadAllText((Join-Path $root 'packaging/windows/installer.nsi'))
$begin = '; BEGIN MCSM_UPGRADE_GUARD'
$end = '; END MCSM_UPGRADE_GUARD'
$start = $template.IndexOf($begin, [StringComparison]::Ordinal)
$finish = $template.IndexOf($end, [StringComparison]::Ordinal)
if ($start -lt 0 -or $finish -le $start -or $template.LastIndexOf($begin, [StringComparison]::Ordinal) -ne $start) {
    throw 'Production guard markers are missing or ambiguous'
}
# Extract production code, NOT an independently reimplemented resolver.
[IO.File]::WriteAllText((Join-Path $stage 'upgrade-guard.nsh'), $template.Substring($start, $finish - $start), [Text.Encoding]::Unicode)
$harness = [IO.File]::ReadAllText((Join-Path $root 'packaging/windows/tests/upgrade-guard.nsi'))
[IO.File]::WriteAllText((Join-Path $stage 'test.nsi'), $harness, [Text.Encoding]::Unicode)
Push-Location $stage
try {
    & $compiler /V3 "/DTESTKEY=$testKey" "/DSTAGEDIR=$stage" test.nsi
    if ($LASTEXITCODE -ne 0) { throw "Native guard harness compilation failed ($LASTEXITCODE)" }
    $process = Start-Process (Join-Path $stage 'upgrade-guard-test.exe') -ArgumentList '/S' -PassThru
    if (-not $process.WaitForExit(60000)) {
        # Only this owned test process, never a name-based process kill.
        $process.Kill($true)
        $process.WaitForExit()
        throw 'Native guard harness timed out'
    }
    $process.Refresh()
    $log = Join-Path $stage 'result.log'
    if (Test-Path -LiteralPath $log) { Get-Content -LiteralPath $log }
    if ($process.ExitCode -ne 0) { throw "Native guard harness failed ($($process.ExitCode)); see $stage" }
    if (-not (Test-Path -LiteralPath $log) -or (Get-Content -LiteralPath $log -Raw) -notmatch '^PASS isolated NSIS') {
        throw 'Missing native guard PASS marker'
    }
    $canary = Join-Path $stage 'Старая версия с пробелами/settings-canary.txt'
    if ((Get-Content -LiteralPath $canary -Raw) -ne 'keep-user-data') { throw 'Test data canary changed' }
} finally {
    Pop-Location
    # Exact GUID-owned non-app key only. Never touch installed app/HKLM state.
    if (Test-Path -LiteralPath $registryPath) { Remove-Item -LiteralPath $registryPath -Recurse -Force }
}
