[CmdletBinding()]
param(
    [string]$DistributionDirectory = (Join-Path $PSScriptRoot '..\dist'),
    [ValidateSet('V3', 'V6', 'All')]
    [string]$ReleaseVersion = 'All',
    [switch]$RequireInstaller
)
$ErrorActionPreference = 'Stop'; Set-StrictMode -Version Latest
$dist = [IO.Path]::GetFullPath($DistributionDirectory)

function Test-NoSecretLeaks {
    param([string]$TargetDir)
    $leaks = @(Get-ChildItem $TargetDir -Recurse -File | Where-Object {
        $_.Extension -in '.pdb','.db','.sqlite3','.jsonl','.log','.env','.bak' -or $_.Name -match '(^|[._-])(secret|credential)s?([._-]|$)'
    })
    if ($leaks.Count -gt 0) {
        throw "Disallowed dev/data files in release package ($TargetDir): $(($leaks | ForEach-Object Name) -join ', ')"
    }
}

function Test-BackendConfigBoot {
    param([string]$BackendExe)
    $tmpRoot = Join-Path ([IO.Path]::GetTempPath()) ("son-verify-" + [guid]::NewGuid().ToString('N'))
    try {
        New-Item -ItemType Directory -Force -Path $tmpRoot | Out-Null
        & $BackendExe --root-dir $tmpRoot --check-config
        if ($LASTEXITCODE -ne 0) { throw "Packaged backend configuration check failed for $BackendExe." }
    } finally {
        if (Test-Path $tmpRoot) { Remove-Item -LiteralPath $tmpRoot -Recurse -Force -ErrorAction SilentlyContinue }
    }
}

if ($ReleaseVersion -in 'V3', 'All') {
    $required = @(
        'SON-V3-Release\SON.Desktop.exe',
        'SON-V3-Release\son-backend.exe',
        'SON-V3-Portable-x64.zip',
        'SHA256SUMS.txt',
        'release-manifest.json',
        'THIRD_PARTY_NOTICES.txt',
        'sbom\Cargo.lock',
        'sbom\release-files.json'
    )
    if ($RequireInstaller -or (Test-Path (Join-Path $dist 'SON-V3-Setup-x64.exe'))) {
        $required += 'SON-V3-Setup-x64.exe'
    }

    foreach ($item in $required) {
        if (-not (Test-Path (Join-Path $dist $item))) { throw "Missing V3 release artifact: $item" }
    }

    Test-NoSecretLeaks -TargetDir (Join-Path $dist 'SON-V3-Release')

    $errors = @()
    foreach ($line in Get-Content (Join-Path $dist 'SHA256SUMS.txt')) {
        if ($line -match '^([0-9A-Fa-f]{64}) \*(.+)$') {
            $rel = $matches[2]
            $target = Join-Path $dist $rel
            if (-not (Test-Path $target)) { $errors += "$rel (missing)"; continue }
            $actual = (Get-FileHash $target -Algorithm SHA256).Hash.ToLowerInvariant()
            if ($actual -ne $matches[1].ToLowerInvariant()) { $errors += $rel }
        }
    }
    if ($errors) { throw "V3 Checksum failures: $($errors -join ', ')" }

    $manifest = Get-Content (Join-Path $dist 'release-manifest.json') -Raw | ConvertFrom-Json
    foreach ($art in $manifest.artifacts) {
        $artPath = Join-Path $dist $art.name
        if (-not (Test-Path $artPath)) { throw "Manifest lists missing artifact: $($art.name)" }
        $hash = (Get-FileHash $artPath -Algorithm SHA256).Hash
        if ($hash -ne $art.sha256) { throw "Manifest hash mismatch for $($art.name)" }
    }

    Test-BackendConfigBoot -BackendExe (Join-Path $dist 'SON-V3-Release\son-backend.exe')
}

if ($ReleaseVersion -in 'V6', 'All') {
    $v6Dir = Join-Path $dist 'SON-V6.0-Release'
    $v6Zip = Join-Path $dist 'SON-V6.0-Portable-x64.zip'
    $v6Sum = Join-Path $dist 'SON-V6.0-SHA256SUMS.txt'
    $v6Exe = Join-Path $v6Dir 'SON.Desktop.exe'
    $v6Backend = Join-Path $v6Dir 'son-backend.exe'
    $v6Sbom = Join-Path $v6Dir 'sbom_v6.json'

    foreach ($req in @($v6Exe, $v6Backend, $v6Zip, $v6Sum, $v6Sbom)) {
        if (-not (Test-Path $req)) { throw "Missing V6.0 release artifact: $req" }
    }
    if ($RequireInstaller -and -not (Test-Path (Join-Path $dist 'SON-V6.0-Setup-x64.exe'))) {
        throw 'Missing V6.0 installer: SON-V6.0-Setup-x64.exe'
    }

    Test-NoSecretLeaks -TargetDir $v6Dir

    foreach ($line in Get-Content $v6Sum) {
        if ($line -match '^([0-9A-Fa-f]{64})\s{2}(.+)$') {
            $name = $matches[2].Trim()
            $target = if ($name -in 'SON.Desktop.exe', 'son-backend.exe') { Join-Path $v6Dir $name } else { Join-Path $dist $name }
            if (-not (Test-Path $target)) { throw "V6.0 checksum target missing: $name" }
            $actual = (Get-FileHash -LiteralPath $target -Algorithm SHA256).Hash.ToLowerInvariant()
            if ($actual -ne $matches[1].ToLowerInvariant()) { throw "V6.0 checksum mismatch: $name" }
        }
    }

    Test-BackendConfigBoot -BackendExe $v6Backend
}
