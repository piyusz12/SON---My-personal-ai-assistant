[CmdletBinding(SupportsShouldProcess, ConfirmImpact = 'High')]
param(
    [Parameter(Mandatory)][string]$BackupArchive,
    [string]$DataRoot = (Join-Path $env:LOCALAPPDATA 'SON'),
    [string]$ExpectedSha256,
    [string]$ManifestPath,
    [switch]$Force
)
$ErrorActionPreference = 'Stop'; Set-StrictMode -Version Latest

if (-not (Test-Path -LiteralPath $BackupArchive)) { throw "Backup archive not found: $BackupArchive" }
$archiveItem = Get-Item -LiteralPath $BackupArchive
if ($archiveItem.Length -le 22) { throw "Backup archive is empty or truncated: $BackupArchive" }

# 1. Validate backup manifest & SHA-256 BEFORE modifying any target directory
$metaFile = if ($ManifestPath) { $ManifestPath } else { "$BackupArchive.json" }
if (-not (Test-Path -LiteralPath $metaFile)) { throw "Backup manifest not found: $metaFile" }
try {
    $meta = Get-Content -LiteralPath $metaFile -Raw | ConvertFrom-Json
} catch {
    throw "Corrupted backup manifest JSON: $metaFile"
}
if (-not $meta.PSObject.Properties['schema_version'] -or $meta.schema_version -ne 1 -or -not $meta.PSObject.Properties['sha256'] -or [string]::IsNullOrWhiteSpace($meta.sha256)) {
    throw "Invalid backup manifest schema in $metaFile"
}

$actualSha = (Get-FileHash -LiteralPath $BackupArchive -Algorithm SHA256).Hash
if ($actualSha -ne $meta.sha256.ToString().Trim().ToUpperInvariant()) {
    throw "Backup SHA-256 mismatch against manifest ($actualSha != $($meta.sha256))."
}
if ($ExpectedSha256 -and ($actualSha -ne $ExpectedSha256.Trim().ToUpperInvariant())) {
    throw "Backup SHA-256 mismatch against expected hash."
}

# Verify ZIP structure cleanly before extraction
Add-Type -AssemblyName System.IO.Compression.FileSystem
try {
    $zip = [System.IO.Compression.ZipFile]::OpenRead($BackupArchive)
    $entryCount = $zip.Entries.Count
    $zip.Dispose()
    if ($entryCount -eq 0) { throw "Backup archive contains zero entries." }
} catch {
    throw "Corrupted or unreadable backup ZIP: $($_.Exception.Message)"
}

$resolvedData = [IO.Path]::GetFullPath($DataRoot)
$parent = Split-Path -Parent $resolvedData
New-Item -ItemType Directory -Force -Path $parent | Out-Null

# 2. Extract into staging and validate non-empty output
$staging = Join-Path $parent ('.son-restore-' + [guid]::NewGuid().ToString('N'))
try {
    Expand-Archive -LiteralPath $BackupArchive -DestinationPath $staging -Force
    $extractedFiles = @(Get-ChildItem -LiteralPath $staging -Recurse -File)
    if ($extractedFiles.Count -eq 0) {
        throw "Incomplete extraction: no files present in staging directory."
    }

    # 3. Require explicit user confirmation (skip only when -Force / -Confirm:$false is passed intentionally)
    if ($Force) { $ConfirmPreference = 'None' }
    if (-not $PSCmdlet.ShouldProcess($resolvedData, "Restore verified backup ($($extractedFiles.Count) files)")) {
        return
    }

    # 4. Create pre-restore safety backup outside DataRoot
    $safetyDir = Join-Path $parent 'son-pre-restore-backups'
    if (Test-Path -LiteralPath $resolvedData) {
        $existingContent = @(Get-ChildItem -LiteralPath $resolvedData -Force | Where-Object Name -ne 'backups')
        if ($existingContent.Count -gt 0) {
            & (Join-Path $PSScriptRoot 'backup-user-data.ps1') -DataRoot $resolvedData -BackupDirectory $safetyDir | Out-Null
        }
    }

    # 5. Atomic directory swap with guaranteed rollback if interrupted/failed
    $preSwapPath = $null
    if (Test-Path -LiteralPath $resolvedData) {
        $preSwapPath = Join-Path $parent ('.son-pre-restore-' + (Get-Date -Format 'yyyyMMdd-HHmmss') + '-' + [guid]::NewGuid().ToString('N').Substring(0,6))
        Rename-Item -LiteralPath $resolvedData -NewName (Split-Path -Leaf $preSwapPath)
    }

    try {
        Move-Item -LiteralPath $staging -Destination $resolvedData
    } catch {
        if ($preSwapPath -and (Test-Path -LiteralPath $preSwapPath) -and -not (Test-Path -LiteralPath $resolvedData)) {
            Move-Item -LiteralPath $preSwapPath -Destination $resolvedData -Force
        }
        throw "Restoration swap failed and rolled back cleanly: $($_.Exception.Message)"
    }
} finally {
    if (Test-Path -LiteralPath $staging) {
        Remove-Item -LiteralPath $staging -Recurse -Force -ErrorAction SilentlyContinue
    }
}
