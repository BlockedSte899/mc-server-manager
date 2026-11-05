$ErrorActionPreference = 'Stop'
Set-Location (Join-Path $PSScriptRoot '..')
function Invoke-Checked([scriptblock]$Command) {
    & $Command
    if ($LASTEXITCODE -ne 0) { throw "Native packaging command failed ($LASTEXITCODE)" }
}
$pin = & cargo run --quiet --locked --example package -- packager-version
if ($LASTEXITCODE -ne 0) { throw 'Cannot read cargo-packager version' }
$actual = & cargo packager --version
if ($LASTEXITCODE -ne 0 -or $actual -ne "cargo-packager $pin") { throw 'Wrong cargo-packager version' }
Invoke-Checked { cargo check --workspace --locked }
Invoke-Checked { cargo build --release --locked -p mc-server-manager }
$config = & cargo run --quiet --locked --example package -- config windows
if ($LASTEXITCODE -ne 0) { throw 'Cannot generate packaging config' }
# 0.11.8 downloads its pinned WiX v3 / NSIS toolsets on Windows.
Invoke-Checked { cargo packager --release --config $config }
& (Join-Path $PSScriptRoot 'inspect-windows-packages.ps1')
$output = & cargo run --quiet --locked --example package -- collect windows
if ($LASTEXITCODE -ne 0) { throw 'Cannot collect Windows artifacts' }
# Verify a downloaded installer against this SAME workflow run, not an older
# 2.0.0 file with the same name. No /NCRC or other security bypass is used.
$checksums = @(Get-ChildItem -LiteralPath $output -File | Where-Object { $_.Extension -in '.exe', '.msi' } | Sort-Object Name | ForEach-Object {
    "$((Get-FileHash -LiteralPath $_.FullName -Algorithm SHA256).Hash.ToLowerInvariant())  $($_.Name)"
})
$manifest = New-Item -ItemType File -Path (Join-Path $output 'SHA256SUMS')
Set-Content -LiteralPath $manifest.FullName -Value $checksums -Encoding ascii
