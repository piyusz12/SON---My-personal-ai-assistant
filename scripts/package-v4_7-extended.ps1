<#
.SYNOPSIS
    Stages SON V4.7 Base (Rust + WPF only) or Extended (includes managed Python extensions & lockfile)
    builds cleanly into `dist\SON-V4.7-Base` or `dist\SON-V4.7-Extended` without touching V3 releases.
#>
[CmdletBinding()]
param(
    [ValidateSet('Base', 'Extended')]
    [string]$Edition = 'Base',
    [string]$RuntimeIdentifier = 'win-x64',
    [switch]$SkipBuild
)

$ErrorActionPreference = 'Stop'
$root = (Resolve-Path (Join-Path $PSScriptRoot '..')).Path
$outDir = Join-Path $root ("dist\SON-V4.7-$Edition")

if (-not $SkipBuild) {
    Push-Location $root
    try {
        cargo build --release --bin son-backend
        if ($LASTEXITCODE -ne 0) { throw "Rust backend build failed" }
        dotnet publish "SON.Desktop\SON.Desktop.csproj" -c Release -r $RuntimeIdentifier --self-contained true -p:PublishSingleFile=false -o (Join-Path $outDir '_desktop_stage')
        if ($LASTEXITCODE -ne 0) { throw "WPF desktop publish failed" }
    } finally {
        Pop-Location
    }
}

New-Item -ItemType Directory -Force -Path $outDir | Out-Null
$stageDesktop = Join-Path $outDir '_desktop_stage'
if (Test-Path $stageDesktop) {
    Copy-Item (Join-Path $stageDesktop '*') -Destination $outDir -Recurse -Force
    Remove-Item $stageDesktop -Recurse -Force
}

$backendExe = Join-Path $root 'target\release\son-backend.exe'
if (Test-Path $backendExe) {
    Copy-Item -LiteralPath $backendExe -Destination (Join-Path $outDir 'son-backend.exe') -Force
}

foreach ($folder in 'config', 'skills') {
    $src = Join-Path $root $folder
    if (Test-Path $src) {
        Copy-Item -LiteralPath $src -Destination (Join-Path $outDir "templates\$folder") -Recurse -Force
    }
}

$manifest = [ordered]@{
    schema_version = '1.0'
    edition        = $Edition
    version        = '4.7.0'
    includes_python = ($Edition -eq 'Extended')
    preserves_user_data = $true
    data_root      = '%LOCALAPPDATA%\SON'
}

if ($Edition -eq 'Extended') {
    $pyStage = Join-Path $outDir 'python'
    New-Item -ItemType Directory -Force -Path $pyStage | Out-Null
    Copy-Item -LiteralPath (Join-Path $root 'python\pyproject.toml') -Destination (Join-Path $pyStage 'pyproject.toml') -Force
    Copy-Item -LiteralPath (Join-Path $root 'python\uv.lock') -Destination (Join-Path $pyStage 'uv.lock') -Force
    Copy-Item -LiteralPath (Join-Path $root 'python\README.md') -Destination (Join-Path $pyStage 'README.md') -Force
    Copy-Item -Path (Join-Path $root 'python\schemas') -Destination (Join-Path $pyStage 'schemas') -Recurse -Force
    Copy-Item -Path (Join-Path $root 'python\workers') -Destination (Join-Path $pyStage 'workers') -Recurse -Force
    Copy-Item -Path (Join-Path $root 'python\scripts') -Destination (Join-Path $pyStage 'scripts') -Recurse -Force
    # Strip dev caches cleanly from staged artifact
    Get-ChildItem $pyStage -Directory -Recurse | Where-Object { $_.Name -in '__pycache__', '.pytest_cache', '.venv' } | Remove-Item -Recurse -Force -ErrorAction SilentlyContinue
}

$manifest | ConvertTo-Json -Depth 4 | Set-Content -LiteralPath (Join-Path $outDir 'v4_7_layout.json') -Encoding UTF8
Write-Host "[SON V4.7] Staged $Edition package at $outDir"
