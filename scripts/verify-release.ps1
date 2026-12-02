[CmdletBinding()]
param(
    [string]$DistributionDirectory = (Join-Path $PSScriptRoot '..\dist'),
    [switch]$RequireInstaller
)
$ErrorActionPreference = 'Stop'; Set-StrictMode -Version Latest
$dist = [IO.Path]::GetFullPath($DistributionDirectory)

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
    if (-not (Test-Path (Join-Path $dist $item))) { throw "Missing release artifact: $item" }
}

# Verify zero dev/debug/secret/user-db files leaked into SON-V3-Release
$leaks = @(Get-ChildItem (Join-Path $dist 'SON-V3-Release') -Recurse -File | Where-Object {
    $_.Extension -in '.pdb','.db','.sqlite3','.jsonl','.log','.env','.bak' -or $_.Name -match '(^|[._-])(secret|credential)s?([._-]|$)'
})
if ($leaks.Count -gt 0) {
    throw "Disallowed dev/data files in release package: $(($leaks | ForEach-Object Name) -join ', ')"
}

# Verify every SHA256SUMS.txt entry (case-insensitive hex) and manifest consistency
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
if ($errors) { throw "Checksum failures: $($errors -join ', ')" }

$manifest = Get-Content (Join-Path $dist 'release-manifest.json') -Raw | ConvertFrom-Json
foreach ($art in $manifest.artifacts) {
    $artPath = Join-Path $dist $art.name
    if (-not (Test-Path $artPath)) { throw "Manifest lists missing artifact: $($art.name)" }
    $hash = (Get-FileHash $artPath -Algorithm SHA256).Hash
    if ($hash -ne $art.sha256) { throw "Manifest hash mismatch for $($art.name)" }
}

# Validate backend startup config cleanly inside an isolated temp root (does not pollute dist/)
$tmpRoot = Join-Path ([IO.Path]::GetTempPath()) ("son-verify-" + [guid]::NewGuid().ToString('N'))
try {
    New-Item -ItemType Directory -Force -Path $tmpRoot | Out-Null
    & (Join-Path $dist 'SON-V3-Release\son-backend.exe') --root-dir $tmpRoot --check-config
    if ($LASTEXITCODE -ne 0) { throw 'Packaged backend configuration check failed.' }
} finally {
    if (Test-Path $tmpRoot) { Remove-Item -LiteralPath $tmpRoot -Recurse -Force -ErrorAction SilentlyContinue }
}
