param(
    [Parameter(Mandatory)][string]$Executable,
    [Parameter(Mandatory)][string]$Report,
    [ValidateRange(1,4)][int]$Sessions = 4,
    [ValidateRange(0,86400)][int]$SoakSeconds = 0
)
$ErrorActionPreference = 'Stop'
$binary = (Resolve-Path -LiteralPath $Executable).Path
$reportPath = [System.IO.Path]::GetFullPath($Report)
$data = [System.IO.Path]::ChangeExtension($reportPath, $null) + '-data'
if ((Test-Path -LiteralPath $reportPath) -or (Test-Path -LiteralPath $data)) { throw 'Native verification requires fresh report/data paths' }
New-Item -ItemType Directory -Force -Path (Split-Path -Parent $reportPath) | Out-Null
$hash = (Get-FileHash -LiteralPath $binary -Algorithm SHA256).Hash.ToLowerInvariant()
@{binary_sha256=$hash; sessions=$Sessions; soak_seconds=$SoakSeconds; started_utc=[DateTime]::UtcNow.ToString('o')} | ConvertTo-Json | Set-Content -LiteralPath ($reportPath + '.binary.json')
$arguments = @('--smoke-test','--smoke-sessions',$Sessions.ToString(),'--soak-seconds',$SoakSeconds.ToString(),'--data-dir',('"'+$data+'"'),'--report',('"'+$reportPath+'"'))
$process = Start-Process -FilePath $binary -ArgumentList $arguments -WindowStyle Hidden -PassThru
if (-not $process.WaitForExit((180 + $SoakSeconds) * 1000)) {
    $process.Kill($true)
    $process.WaitForExit()
    throw 'Native executable exceeded its external deadline; the process tree was stopped'
}
if ($process.ExitCode -ne 0) { throw "Native executable failed with exit code $($process.ExitCode)" }
$result = Get-Content -LiteralPath $reportPath -Raw | ConvertFrom-Json
if (-not $result.passed -or $result.sessions -ne $Sessions -or $result.registration_submissions -ne $Sessions) { throw 'Native workflow verification failed' }
Write-Output "PASS: $Sessions native sessions, $($result.steps_completed) steps, SHA256 $hash"
$result | ConvertTo-Json
