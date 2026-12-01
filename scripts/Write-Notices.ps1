param([Parameter(Mandatory)][string]$OutputDirectory)
$ErrorActionPreference = 'Stop'
$project = Split-Path -Parent $PSScriptRoot
Push-Location $project
try {
    $metadata = cargo metadata --locked --format-version 1 --filter-platform x86_64-pc-windows-msvc | ConvertFrom-Json -Depth 100
    if ($LASTEXITCODE -ne 0) { throw 'Cargo dependency metadata failed' }
} finally { Pop-Location }
$nodes = @{}
foreach ($node in $metadata.resolve.nodes) { $nodes[$node.id] = $node }
$reachable = [System.Collections.Generic.HashSet[string]]::new()
$pending = [System.Collections.Generic.Stack[string]]::new()
foreach ($id in $metadata.workspace_members) { $pending.Push($id) }
while ($pending.Count -gt 0) {
    $id = $pending.Pop()
    if ($reachable.Add($id)) {
        foreach ($dependency in $nodes[$id].dependencies) { $pending.Push($dependency) }
    }
}
$inventory = @()
$notices = [System.Text.StringBuilder]::new()
[void]$notices.AppendLine('RustBrAuto Windows distribution: dependency notices')
[void]$notices.AppendLine('License expressions are upstream declarations. The license texts below retain upstream notices.')
foreach ($package in ($metadata.packages | Sort-Object name, version)) {
    if (-not $reachable.Contains($package.id)) { continue }
    if (-not $package.license -and -not $package.license_file) { throw "Missing license declaration: $($package.name)" }
    if ($package.license -match '(A?GPL|SSPL|BUSL|LicenseRef)') { throw "License requires manual review: $($package.name) $($package.license)" }
    $inventory += [pscustomobject]@{name=$package.name; version=$package.version; license=$package.license; repository=$package.repository}
    [void]$notices.AppendLine("`n========== $($package.name) $($package.version) ==========")
    [void]$notices.AppendLine("SPDX: $($package.license)")
    $directory = Split-Path -Parent $package.manifest_path
    $discovered = if ($package.id -in $metadata.workspace_members) {
        Get-ChildItem -LiteralPath $directory -File
    } else { Get-ChildItem -LiteralPath $directory -Recurse -File }
    $files = @($discovered | Where-Object {
        $_.Name -match '^(LICENSE|COPYING|NOTICE|OFL)([-._ ].*)?$' -and $_.Extension -notin @('.rs','.json')
    })
    if ($package.license_file) {
        $declared = [System.IO.Path]::GetFullPath((Join-Path $directory $package.license_file))
        if (Test-Path -LiteralPath $declared) { $files += Get-Item -LiteralPath $declared }
    }
    $files = @($files | Sort-Object FullName -Unique)
    $vendored = Join-Path $project ("vendor\licenses\{0}-{1}.txt" -f $package.name,$package.version)
    if (Test-Path -LiteralPath $vendored) { $files += Get-Item -LiteralPath $vendored }
    if ($files.Count -eq 0) { throw "No redistributable license text found: $($package.name)" }
    foreach ($file in $files) {
        if ($file.Length -gt 4194304) { throw "License file exceeds review budget: $($package.name)" }
        [void]$notices.AppendLine("--- $($file.Name) ---")
        [void]$notices.AppendLine([System.IO.File]::ReadAllText($file.FullName))
    }
}
New-Item -ItemType Directory -Force -Path $OutputDirectory | Out-Null
[System.IO.File]::WriteAllText((Join-Path $OutputDirectory 'THIRD-PARTY-NOTICES.txt'), $notices.ToString(), [System.Text.UTF8Encoding]::new($false))
$inventory | ConvertTo-Json -Depth 5 | Set-Content -LiteralPath (Join-Path $OutputDirectory 'DEPENDENCIES.json') -Encoding utf8NoBOM
Write-Output "License declarations and texts verified for $($inventory.Count) Windows dependency packages."
