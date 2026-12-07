<#
.SYNOPSIS
    Validates SON V4.7's Python runtime, worker manifests, Ruff lints, and pytest suite.
#>
[CmdletBinding()]
param()

$ErrorActionPreference = 'Stop'
$pyRoot = Split-Path -Parent $PSScriptRoot
$venvPy = Join-Path $pyRoot '.venv\Scripts\python.exe'
if (-not (Test-Path $venvPy)) {
    throw "Managed Python runtime not found at '$venvPy'. Run python\scripts\setup_runtime.ps1 first."
}

Push-Location $pyRoot
try {
    & $venvPy --version
    Get-ChildItem (Join-Path $pyRoot 'workers') -Filter 'worker_manifest.json' -Recurse | ForEach-Object {
        $m = Get-Content $_.FullName -Raw | ConvertFrom-Json
        if ($m.schema_version -ne '1.0') { throw "Bad manifest schema in $($_.FullName)" }
        if ($m.permissions.allow_arbitrary_code -ne $false) { throw "Security violation in $($_.FullName): allow_arbitrary_code must be false" }
        Write-Host "[OK] Manifest $($m.worker_id) v$($m.version)"
    }

    $ruff = Join-Path $pyRoot '.venv\Scripts\ruff.exe'
    if (Test-Path $ruff) {
        & $ruff check $pyRoot
        if ($LASTEXITCODE -ne 0) { throw "ruff check failed" }
        & $ruff format --check $pyRoot
        if ($LASTEXITCODE -ne 0) { throw "ruff format check failed" }
    } else {
        Write-Warning "ruff not installed in .venv; skipping lint/format check."
    }

    & $venvPy -m pytest workers -v
    if ($LASTEXITCODE -ne 0) { throw "pytest failed" }
    Write-Host "[SON V4.7] Python validation passed cleanly."
}
finally {
    Pop-Location
}
