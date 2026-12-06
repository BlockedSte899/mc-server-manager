# CI-only extraction; no GUI launch and no installed user data paths.
$ErrorActionPreference = 'Stop'
Set-Location (Join-Path $PSScriptRoot '..')
$root = (Get-Location).Path
$stage = Join-Path $root 'target/package-inspection-windows'
if (Test-Path $stage) { throw 'Inspection output already exists' }
New-Item -ItemType Directory -Path $stage | Out-Null
$installers = @(Get-ChildItem 'target/packages/windows' -File | Where-Object { $_.Extension -in '.exe', '.msi' })
if (@($installers | Where-Object Extension -eq '.exe').Count -ne 1) { throw 'Expected one NSIS installer' }
if (@($installers | Where-Object Extension -eq '.msi').Count -ne 2) { throw 'Expected English and Russian MSI' }
foreach ($installer in $installers) {
    $destination = Join-Path $stage $installer.BaseName
    if ($installer.Extension -eq '.exe') {
        & 7z x $installer.FullName "-o$destination" -y | Out-Null
        if ($LASTEXITCODE -ne 0) { throw 'NSIS extraction failed' }
    } else {
        # Administrative extraction into an owned CI directory, not installation.
        $arguments = @('/a', "`"$($installer.FullName)`"", '/qn', "TARGETDIR=`"$destination`"")
        $process = Start-Process msiexec.exe -ArgumentList $arguments -Wait -PassThru
        if ($process.ExitCode -ne 0) { throw "MSI administrative extraction failed: $($process.ExitCode)" }
    }
    # WiX 0.11.8 retains the source basename; both formats install LICENSE_MIT.
    # The separately collected cargo-packager-LICENSE_MIT is only an artifact alias.
    foreach ($name in @('LICENSE', 'README.md', 'LICENSE_MIT', 'icon.ico')) {
        $source = if ($name -eq 'LICENSE_MIT') { 'packaging/windows/LICENSE_MIT' } elseif ($name -eq 'icon.ico') { 'app/icons/icon.ico' } else { $name }
        $expected = (Get-FileHash (Join-Path $root $source) -Algorithm SHA256).Hash
        $matches = @(Get-ChildItem $destination -Recurse -File -Filter $name)
        if ($matches.Count -eq 0) { throw "Missing installed $name in $($installer.Name)" }
        foreach ($file in $matches) {
            if ((Get-FileHash $file.FullName -Algorithm SHA256).Hash -ne $expected) { throw "Incorrect installed $name" }
        }
    }
    foreach ($binary in @('brassmc.exe', 'zincmc.exe', 'mc-server-manager.exe')) {
        $matches = @(Get-ChildItem $destination -Recurse -File -Filter $binary)
        if ($matches.Count -ne 1) { throw "Expected exactly one installed $binary" }
        $expected = (Get-FileHash (Join-Path $root "target/release/$binary") -Algorithm SHA256).Hash
        if ((Get-FileHash $matches[0].FullName -Algorithm SHA256).Hash -ne $expected) {
            throw "Incorrect installed $binary"
        }
    }
}
