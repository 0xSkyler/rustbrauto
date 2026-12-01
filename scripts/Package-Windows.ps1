param(
    [Parameter(Mandatory)][string]$Executable,
    [Parameter(Mandatory)][string]$OutputDirectory,
    [string]$MakeNsis = '',
    [string]$Bootstrapper = ''
)
$ErrorActionPreference = 'Stop'
$project = Split-Path -Parent $PSScriptRoot
$out = [System.IO.Path]::GetFullPath($OutputDirectory)
$exe = (Resolve-Path -LiteralPath $Executable).Path
New-Item -ItemType Directory -Force -Path $out | Out-Null
$stage = Join-Path $out 'portable-stage'
if (Test-Path -LiteralPath $stage) { throw 'Use a fresh output directory to avoid packaging stale files' }
New-Item -ItemType Directory -Path $stage | Out-Null
Copy-Item -LiteralPath $exe -Destination (Join-Path $out 'RustBrAuto.exe')
Copy-Item -LiteralPath $exe -Destination (Join-Path $stage 'RustBrAuto.exe')
if (-not $Bootstrapper) {
    $Bootstrapper = Join-Path $out 'MicrosoftEdgeWebview2Setup.exe'
    Invoke-WebRequest -Uri 'https://go.microsoft.com/fwlink/p/?LinkId=2124703' -OutFile $Bootstrapper
}
$signature = Get-AuthenticodeSignature -LiteralPath $Bootstrapper
if ($signature.Status -ne 'Valid' -or $signature.SignerCertificate.Subject -notmatch 'O=Microsoft Corporation(?:,|$)') {
    throw 'WebView2 bootstrapper must have a valid Microsoft Authenticode signature'
}
Copy-Item -LiteralPath $Bootstrapper -Destination (Join-Path $stage 'MicrosoftEdgeWebview2Setup.exe')
& (Join-Path $PSScriptRoot 'Write-Notices.ps1') -OutputDirectory $stage
foreach ($name in @('README.md','LICENSE-MIT','LICENSE-APACHE')) {
    Copy-Item -LiteralPath (Join-Path $project $name) -Destination $stage
}
Copy-Item -LiteralPath (Join-Path $project 'docs\USER-GUIDE.md') -Destination $stage
Copy-Item -LiteralPath (Join-Path $project 'docs\LIMITATIONS.md') -Destination $stage
Copy-Item -LiteralPath (Join-Path $project 'docs\SECURITY.md') -Destination $stage
[System.IO.File]::WriteAllText((Join-Path $stage 'portable.flag'), "Store this edition's workspace in the adjacent data directory.`r`n")
[System.IO.File]::WriteAllText((Join-Path $stage 'START-HERE.txt'), "Run RustBrAuto.exe. No Rust or developer tools are required.`r`nWindows 10/11 x64 and the WebView2 Evergreen Runtime are required.`r`nIf prompted, run the Microsoft-signed MicrosoftEdgeWebview2Setup.exe, then restart RustBrAuto.`r`nThis RustBrAuto development release and its installer are UNSIGNED. Read LIMITATIONS.md before use.`r`nThe portable workspace is in data. Keep it private. DPAPI vaults are bound to your Windows user/machine; use encrypted vault backup to move credentials.`r`n")
Compress-Archive -Path (Join-Path $stage '*') -DestinationPath (Join-Path $out 'RustBrAuto-Windows-x64-Portable.zip') -CompressionLevel Optimal
if (-not $MakeNsis) {
    $command = Get-Command makensis.exe -ErrorAction SilentlyContinue
    if ($command) { $MakeNsis = $command.Source }
    else { $MakeNsis = Join-Path ${env:ProgramFiles(x86)} 'NSIS\makensis.exe' }
}
if (-not (Test-Path -LiteralPath $MakeNsis)) { throw 'NSIS is required to build the installer' }
& $MakeNsis "/DSTAGE=$stage" "/DOUTPUT=$out\RustBrAuto-Windows-x64-Setup.exe" (Join-Path $project 'packaging\windows.nsi')
if ($LASTEXITCODE -ne 0) { throw 'NSIS installer compilation failed' }
$names = @('RustBrAuto.exe','RustBrAuto-Windows-x64-Portable.zip','RustBrAuto-Windows-x64-Setup.exe')
$lines = foreach ($name in $names) { "{0}  {1}" -f (Get-FileHash -LiteralPath (Join-Path $out $name) -Algorithm SHA256).Hash.ToLowerInvariant(), $name }
$lines | Set-Content -LiteralPath (Join-Path $out 'SHA256SUMS.txt') -Encoding ascii
$signature | Select-Object Status,@{n='Signer';e={$_.SignerCertificate.Subject}} | ConvertTo-Json | Set-Content -LiteralPath (Join-Path $out 'runtime-signature.json')
Write-Output "Packaged three Windows assets and checksums at $out. RustBrAuto assets are unsigned."
