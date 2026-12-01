param([Parameter(Mandatory)][string]$PackageDirectory, [Parameter(Mandatory)][string]$TestDirectory)
$ErrorActionPreference = 'Stop'
$package = (Resolve-Path -LiteralPath $PackageDirectory).Path
$test = [System.IO.Path]::GetFullPath($TestDirectory)
if (Test-Path -LiteralPath $test) { throw 'Package testing requires a fresh directory' }
if ($test.Contains(' ')) { throw 'Use a test directory without spaces for the NSIS silent /D argument' }
if (Test-Path 'HKCU:\Software\RustBrAuto') { throw 'An installed RustBrAuto exists; refusing to replace its installation registration during a package test' }
New-Item -ItemType Directory -Path $test | Out-Null
$checked = [System.Collections.Generic.HashSet[string]]::new()
foreach ($line in (Get-Content -LiteralPath (Join-Path $package 'SHA256SUMS.txt'))) {
    if ($line -notmatch '^([a-f0-9]{64})  (RustBrAuto\.exe|RustBrAuto-Windows-x64-(Portable\.zip|Setup\.exe))$') { throw 'Malformed checksum entry' }
    $expected=$Matches[1]; $name=$Matches[2]
    if (-not $checked.Add($name)) { throw 'Duplicate checksum entry' }
    if ((Get-FileHash -LiteralPath (Join-Path $package $name) -Algorithm SHA256).Hash -ne $expected) { throw "Checksum mismatch: $name" }
}
if ($checked.Count -ne 3) { throw 'Missing release asset checksum' }
$image = [System.IO.File]::ReadAllBytes((Join-Path $package 'RustBrAuto.exe'))
$pe = [BitConverter]::ToInt32($image, 0x3c)
if ($image[0] -ne 0x4d -or $image[1] -ne 0x5a -or [BitConverter]::ToUInt16($image,$pe+4) -ne 0x8664) { throw 'Release executable is not a Windows x64 PE image' }
$portable = Join-Path $test 'portable'
Expand-Archive -LiteralPath (Join-Path $package 'RustBrAuto-Windows-x64-Portable.zip') -DestinationPath $portable
if (-not (Test-Path -LiteralPath (Join-Path $portable 'portable.flag'))) { throw 'Portable workspace marker missing' }
$process=Start-Process -FilePath (Join-Path $portable 'RustBrAuto.exe') -ArgumentList @('--self-check','--report',(Join-Path $test 'portable-check.json')) -WindowStyle Hidden -PassThru -Wait
if ($process.ExitCode -ne 0 -or -not (Get-Content -LiteralPath (Join-Path $test 'portable-check.json') -Raw | ConvertFrom-Json).passed) { throw 'Portable executable self-check failed' }
$install = Join-Path $test 'installed'
$process=Start-Process -FilePath (Join-Path $package 'RustBrAuto-Windows-x64-Setup.exe') -ArgumentList @('/S',"/D=$install") -WindowStyle Hidden -PassThru -Wait
if ($process.ExitCode -ne 0 -or -not (Test-Path -LiteralPath (Join-Path $install 'RustBrAuto.exe'))) { throw 'Silent installer failed' }
if ((Get-ItemProperty 'HKCU:\Software\RustBrAuto').InstallLocation -ne $install) { throw 'Installation registration mismatch' }
$process=Start-Process -FilePath (Join-Path $install 'RustBrAuto.exe') -ArgumentList @('--self-check','--report',(Join-Path $test 'installed-check.json')) -WindowStyle Hidden -PassThru -Wait
if ($process.ExitCode -ne 0 -or -not (Get-Content -LiteralPath (Join-Path $test 'installed-check.json') -Raw | ConvertFrom-Json).passed) { throw 'Installed executable self-check failed' }
$preserved=Join-Path $install 'user-created.txt'
'Uninstaller must preserve files it did not install.' | Set-Content -LiteralPath $preserved
$process=Start-Process -FilePath (Join-Path $install 'Uninstall.exe') -ArgumentList @('/S',"_?=$install") -WindowStyle Hidden -PassThru -Wait
if ($process.ExitCode -ne 0 -or (Test-Path -LiteralPath (Join-Path $install 'RustBrAuto.exe')) -or -not (Test-Path -LiteralPath $preserved)) { throw 'Uninstall or data preservation check failed' }
if (Test-Path 'HKCU:\Software\RustBrAuto') { throw 'Installation registration was not removed' }
$result=[ordered]@{passed=$true; x64_pe=$true; sha256_assets=$checked.Count; portable_startup=$true; installer=$true; installed_startup=$true; uninstall_preserves_unknown_files=$true; application_signature=(Get-AuthenticodeSignature -LiteralPath (Join-Path $package 'RustBrAuto.exe')).Status.ToString()}
$result | ConvertTo-Json | Set-Content -LiteralPath (Join-Path $package 'package-test.json')
$result | ConvertTo-Json
