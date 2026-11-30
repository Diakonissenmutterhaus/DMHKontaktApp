param([Parameter(Mandatory=$true)][string]$Installer)
$ErrorActionPreference = 'Stop'
$product = 'DMH Update Fixture'
$installDir = [IO.Path]::GetFullPath((Join-Path $env:LOCALAPPDATA $product))
$userRoot = [IO.Path]::GetFullPath($env:LOCALAPPDATA).TrimEnd('\') + '\'
if ($installDir -ne ($userRoot + $product)) { throw 'Unexpected test destination' }
$uninstallKey = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\DMH Update Fixture'
$productKey = 'HKCU:\Software\DMH Update Test\DMH Update Fixture'
if ((Test-Path -LiteralPath $installDir) -or (Test-Path -LiteralPath $uninstallKey) -or (Test-Path -LiteralPath $productKey)) { throw 'Fixture already exists; refusing to touch existing data' }
if ([IO.Path]::GetFileName($Installer) -ne 'DMH Update Fixture_0.1.48_x64-setup.exe') { throw 'Only the isolated fixture installer is allowed' }
$identity = [Security.Principal.WindowsIdentity]::GetCurrent()
$principal = New-Object Security.Principal.WindowsPrincipal($identity)
if ($principal.IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)) { throw 'Run this test with a standard, non-elevated token' }
$shortcutRoots = @([Environment]::GetFolderPath('Desktop'), [Environment]::GetFolderPath('Programs'))
foreach ($root in $shortcutRoots) { if (Test-Path -LiteralPath (Join-Path $root "$product.lnk")) { throw 'Fixture shortcut already exists' } }
try {
    New-Item -ItemType Directory -Path $installDir | Out-Null
    [IO.File]::WriteAllText((Join-Path $installDir 'existing-data.txt'), 'keep this data')
    New-Item -Path $uninstallKey -Force | Out-Null
    New-ItemProperty -Path $uninstallKey -Name DisplayVersion -Value '0.1.47' | Out-Null
    New-ItemProperty -Path $uninstallKey -Name InstallLocation -Value 'C:\Program Files\DMH Update Fixture' | Out-Null
    New-ItemProperty -Path $uninstallKey -Name UninstallString -Value 'C:\does-not-exist\must-not-launch.exe' | Out-Null
    New-Item -Path $productKey -Force | Out-Null
    Set-Item -LiteralPath $productKey -Value 'C:\Program Files\DMH Update Fixture'
    $parent = Start-Process powershell.exe -WindowStyle Hidden -PassThru -ArgumentList '-NoProfile','-Command','Start-Sleep -Seconds 3'
    $timer = [Diagnostics.Stopwatch]::StartNew()
    $process = Start-Process -FilePath $Installer -WindowStyle Hidden -PassThru -ArgumentList @('/S','/R','/UPDATE',"/DMHPID=$($parent.Id)",'/D=C:\Program Files\DMH Update Fixture')
    if (-not $process.WaitForExit(45000)) { throw 'Fixture installer timed out' }
    if ($process.ExitCode -ne 0) { throw "Installer failed: $($process.ExitCode)" }
    if ($timer.Elapsed.TotalSeconds -lt 2) { throw 'Installer did not wait for the old process' }
    $marker = Join-Path $installDir 'launched.txt'
    for ($i=0; $i -lt 30 -and -not (Test-Path -LiteralPath $marker); $i++) { Start-Sleep -Milliseconds 100 }
    if (-not (Test-Path -LiteralPath $marker)) { throw 'App did not relaunch' }
    if ([IO.File]::ReadAllText((Join-Path $installDir 'existing-data.txt')) -ne 'keep this data') { throw 'Existing data changed' }
    $registered = (Get-ItemProperty -LiteralPath $uninstallKey).InstallLocation.Trim('"')
    if ($registered -ne $installDir) { throw "Wrong install directory: $registered" }
    foreach ($root in $shortcutRoots) {
        $link = Join-Path $root "$product.lnk"
        if (-not (Test-Path -LiteralPath $link)) { throw "Missing user shortcut: $link" }
        $shell = New-Object -ComObject WScript.Shell
        if ($shell.CreateShortcut($link).TargetPath -ne (Join-Path $installDir 'dmh-update-fixture.exe')) { throw 'Wrong shortcut target' }
    }
    # A second silent update must remain repeatable and retain the same data.
    $again = Start-Process -FilePath $Installer -WindowStyle Hidden -Wait -PassThru -ArgumentList '/S','/UPDATE'
    if ($again.ExitCode -ne 0) { throw "Second update failed: $($again.ExitCode)" }
    if ([IO.File]::ReadAllText((Join-Path $installDir 'existing-data.txt')) -ne 'keep this data') { throw 'Repeated update changed data' }
    Write-Output 'PASS: non-elevated install, parent handoff, protected-path override ignored, data preserved, user shortcuts, relaunch and repeated update.'
} finally {
    # Only this named test product is removed, never DMH Backup or its database.
    foreach ($root in $shortcutRoots) {
        $link = Join-Path $root "$product.lnk"
        if (Test-Path -LiteralPath $link) { Remove-Item -LiteralPath $link -Force }
    }
    if (Test-Path -LiteralPath $uninstallKey) { Remove-Item -LiteralPath $uninstallKey -Recurse -Force }
    if (Test-Path -LiteralPath $productKey) { Remove-Item -LiteralPath $productKey -Recurse -Force }
    if ((Test-Path -LiteralPath $installDir) -and ([IO.Path]::GetFullPath($installDir) -eq ($userRoot + $product))) { Remove-Item -LiteralPath $installDir -Recurse -Force }
}
