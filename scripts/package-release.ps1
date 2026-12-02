[CmdletBinding()]
param([string]$OutputDir = (Join-Path $PSScriptRoot "..\dist\SON-V3-Release"), [string]$RuntimeIdentifier = "win-x64", [switch]$SkipBuild)
$ErrorActionPreference = 'Stop'; Set-StrictMode -Version Latest
$root = (Resolve-Path (Join-Path $PSScriptRoot '..')).Path; $output = [IO.Path]::GetFullPath($OutputDir)
$logDir = Join-Path $root 'dist\logs'; New-Item -ItemType Directory -Force -Path $logDir | Out-Null
Start-Transcript -Path (Join-Path $logDir 'package-release.log') -Append | Out-Null
try {
    if (Test-Path $output) { Remove-Item -LiteralPath $output -Recurse -Force }; New-Item -ItemType Directory -Force -Path $output | Out-Null
    if (-not $SkipBuild) { & (Join-Path $PSScriptRoot 'build-release.ps1') -RuntimeIdentifier $RuntimeIdentifier }
    $backend = Join-Path $root 'target\release\son-backend.exe'; $desktop = Join-Path $root "SON.Desktop\bin\Release\net8.0-windows\$RuntimeIdentifier\publish"
    if (-not (Test-Path $backend)) { throw "Missing release backend: $backend" }; if (-not (Test-Path (Join-Path $desktop 'SON.Desktop.exe'))) { throw "Missing published desktop: $desktop" }
    Copy-Item -Path (Join-Path $desktop '*') -Destination $output -Recurse -Force; Copy-Item -LiteralPath $backend -Destination (Join-Path $output 'son-backend.exe') -Force
    New-Item -ItemType Directory -Force -Path (Join-Path $output 'templates') | Out-Null
    foreach ($folder in 'config','skills') { $source = Join-Path $root $folder; if (Test-Path $source) { Copy-Item -LiteralPath $source -Destination (Join-Path $output "templates\$folder") -Recurse -Force } }
    $leaks = @(Get-ChildItem $output -Recurse -File | Where-Object { $_.Extension -in '.pdb','.db','.sqlite3','.jsonl','.log','.env','.bak' })
    if ($leaks.Count -gt 0) { throw "Release leak check failed: $(($leaks | ForEach-Object Name) -join ', ')" }
    @{ schema_version = 1; data_root = '%LOCALAPPDATA%\\SON'; notes = 'Program files are immutable. Templates are copied only when absent.' } | ConvertTo-Json | Set-Content -LiteralPath (Join-Path $output 'release-layout.json') -Encoding UTF8
    $tmpCfgCheck = Join-Path ([IO.Path]::GetTempPath()) ("son-cfgchk-" + [guid]::NewGuid().ToString('N'))
    try {
        New-Item -ItemType Directory -Force -Path $tmpCfgCheck | Out-Null
        & (Join-Path $output 'son-backend.exe') --root-dir $tmpCfgCheck --check-config; if ($LASTEXITCODE -ne 0) { throw 'Staged backend configuration validation failed.' }
    } finally {
        if (Test-Path $tmpCfgCheck) { Remove-Item -LiteralPath $tmpCfgCheck -Recurse -Force -ErrorAction SilentlyContinue }
    }
    & (Join-Path $PSScriptRoot 'create-portable.ps1') -ReleaseDirectory $output
    & (Join-Path $PSScriptRoot 'generate-release-metadata.ps1') -ReleaseDirectory $output
} finally { Stop-Transcript | Out-Null }
