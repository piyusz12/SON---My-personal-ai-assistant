<#
.SYNOPSIS
    Sets up SON V4.7's isolated, `uv`-managed Python runtime under `python\.venv`.
.DESCRIPTION
    Evaluates `uv`, pins Python >=3.12,<3.15, creates or updates `python\.venv` from `uv.lock`,
    and installs only requested optional dependency groups (`doc`, `ml`, `dev`) without modifying
    system Python or requiring Python for Base SON installations.
#>
[CmdletBinding()]
param(
    [ValidateSet('base', 'doc', 'ml', 'dev', 'doc,dev', 'doc,ml', 'doc,ml,dev', 'all')]
    [string]$Extras = 'doc,ml,dev',
    [switch]$Offline
)

$ErrorActionPreference = 'Stop'
$pyRoot = Split-Path -Parent $PSScriptRoot
Push-Location $pyRoot
try {
    $uvCmd = Get-Command uv -ErrorAction SilentlyContinue
    if (-not $uvCmd) {
        $fallback = Join-Path $env:USERPROFILE '.local\bin\uv.exe'
        if (Test-Path $fallback) { $uvCmd = Get-Command $fallback }
    }
    if (-not $uvCmd) {
        throw "uv is not installed or not on PATH. Install uv from https://docs.astral.sh/uv/ before provisioning SON Python extensions."
    }

    Write-Host "[SON V4.7] Using $($uvCmd.Source)"
    $syncArgs = @('sync', '--python', '>=3.12,<3.15')
    if ($Offline) { $syncArgs += '--offline' }

    if (Test-Path (Join-Path $pyRoot 'uv.lock')) {
        $syncArgs += '--locked'
    }

    if ($Extras -eq 'all') {
        $syncArgs += @('--all-extras')
    } elseif ($Extras -ne 'base') {
        foreach ($g in ($Extras -split ',')) {
            $trimmed = $g.Trim()
            if ($trimmed) { $syncArgs += @('--extra', $trimmed) }
        }
    }

    & $uvCmd.Source @syncArgs
    if ($LASTEXITCODE -ne 0) { throw "uv sync exited with code $LASTEXITCODE" }

    Write-Host "[SON V4.7] Managed Python environment ready at $(Join-Path $pyRoot '.venv\Scripts\python.exe')"
}
finally {
    Pop-Location
}
