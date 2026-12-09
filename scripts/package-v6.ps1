<#
.SYNOPSIS
    Builds and stages SON V6.0 release directory, portable ZIP, Inno Setup installer, SBOM, and SHA-256 checksums
    without modifying any V3, V5, or V5.1 release artifacts.
#>
[CmdletBinding()]
param(
    [string]$RuntimeIdentifier = 'win-x64',
    [switch]$SkipBuild,
    [switch]$SkipInstaller
)

$ErrorActionPreference = 'Stop'
$root = (Resolve-Path (Join-Path $PSScriptRoot '..')).Path
$distDir = Join-Path $root 'dist'
$outDir = Join-Path $distDir 'SON-V6.0-Release'
$zipPath = Join-Path $distDir 'SON-V6.0-Portable-x64.zip'
$issPath = Join-Path $root 'installer\SON_V6.iss'
$isccExe = 'C:\Users\piyush\AppData\Local\Programs\Inno Setup 6\ISCC.exe'
$env:SON_VERSION = '6.0.0'

if (-not $SkipBuild) {
    Push-Location $root
    try {
        cargo build --workspace --release --bin son-backend
        if ($LASTEXITCODE -ne 0) { throw 'Rust workspace release build failed.' }
    } finally {
        Pop-Location
    }
}

if (Test-Path $outDir) { Remove-Item $outDir -Recurse -Force }
New-Item -ItemType Directory -Force -Path $outDir | Out-Null

if (-not $SkipBuild) {
    Push-Location $root
    try {
        dotnet publish 'SON.Desktop\SON.Desktop.csproj' -c Release -r $RuntimeIdentifier --self-contained true -p:PublishSingleFile=false -p:DebugType=None -p:DebugSymbols=false -o $outDir
        if ($LASTEXITCODE -ne 0) { throw 'WPF SON.Desktop Release publish failed.' }
    } finally {
        Pop-Location
    }
}

Get-ChildItem $outDir -Recurse -File -Filter '*.pdb' | Remove-Item -Force -ErrorAction SilentlyContinue
$devLeaks = @(Get-ChildItem $outDir -Recurse -File | Where-Object { $_.Extension -in '.pdb','.db','.sqlite3','.jsonl','.log','.env','.bak' })
if ($devLeaks.Count -gt 0) { throw "Release leak check failed: $(($devLeaks | ForEach-Object Name) -join ', ')" }

$backendExe = Join-Path $root 'target\release\son-backend.exe'
if (-not (Test-Path $backendExe)) { throw "Missing release backend binary at $backendExe" }
Copy-Item -LiteralPath $backendExe -Destination (Join-Path $outDir 'son-backend.exe') -Force

foreach ($folder in 'config', 'skills') {
    $src = Join-Path $root $folder
    if (Test-Path $src) {
        Copy-Item -LiteralPath $src -Destination (Join-Path $outDir "templates\$folder") -Recurse -Force
    }
}

$pyStage = Join-Path $outDir 'python'
New-Item -ItemType Directory -Force -Path $pyStage | Out-Null
foreach ($f in 'pyproject.toml', 'uv.lock', 'README.md') {
    $srcFile = Join-Path $root "python\$f"
    if (Test-Path $srcFile) { Copy-Item -LiteralPath $srcFile -Destination (Join-Path $pyStage $f) -Force }
}
foreach ($d in 'schemas', 'workers', 'scripts') {
    $srcSub = Join-Path $root "python\$d"
    if (Test-Path $srcSub) { Copy-Item -Path $srcSub -Destination (Join-Path $pyStage $d) -Recurse -Force }
}
Get-ChildItem $pyStage -Directory -Recurse | Where-Object { $_.Name -in '__pycache__', '.pytest_cache', '.venv' } | Remove-Item -Recurse -Force -ErrorAction SilentlyContinue

# Generate SBOM & Release Manifest
$sbom = [ordered]@{
    schema_version    = '6.0'
    product           = 'SON Personal AI Coworker Platform'
    version           = '6.0.0'
    generated_utc     = (Get-Date).ToUniversalTime().ToString('o')
    code_signing      = 'unsigned (dev release build - Authenticode signing not provisioned)'
    runtime_arch      = $RuntimeIdentifier
    components        = @('son-backend.exe (Rust)', 'SON.Desktop.exe (.NET 8 WPF 6.0.0)', 'python/ (CPython uv runtime)', 'Inno Setup 6 per-user installer')
    user_data_root    = '%LOCALAPPDATA%\SON'
}
$sbom | ConvertTo-Json -Depth 4 | Set-Content -LiteralPath (Join-Path $outDir 'sbom_v6.json') -Encoding UTF8

# Build Portable Archive
if (Test-Path $zipPath) { Remove-Item $zipPath -Force }
Compress-Archive -Path (Join-Path $outDir '*') -DestinationPath $zipPath -CompressionLevel Optimal

# Build Inno Setup Installer
$setupExe = Join-Path $distDir 'SON-V6.0-Setup-x64.exe'
if (-not $SkipInstaller) {
    if (-not (Test-Path $isccExe)) { throw "ISCC.exe not found at $isccExe" }
    if (Test-Path $setupExe) { Remove-Item $setupExe -Force }
    & $isccExe $issPath
    if ($LASTEXITCODE -ne 0) { throw 'Inno Setup compilation failed.' }
}

# Generate SHA-256 Checksums for V6.0 deliverables cleanly
$sumTargets = @($zipPath, $setupExe, (Join-Path $outDir 'son-backend.exe'), (Join-Path $outDir 'SON.Desktop.exe')) | Where-Object { Test-Path $_ }
$checksumLines = foreach ($t in $sumTargets) {
    $h = (Get-FileHash -LiteralPath $t -Algorithm SHA256).Hash.ToLowerInvariant()
    "$h  $([System.IO.Path]::GetFileName($t))"
}
$checksumPath = Join-Path $distDir 'SON-V6.0-SHA256SUMS.txt'
$checksumLines | Set-Content -LiteralPath $checksumPath -Encoding UTF8

Write-Host '[SON V6] Release staging complete:'
Write-Host "  Release dir : $outDir"
Write-Host "  Portable ZIP: $zipPath"
Write-Host "  Setup EXE   : $setupExe"
Write-Host "  Checksums   : $checksumPath"
