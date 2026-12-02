[CmdletBinding()]
param([string]$DataRoot = (Join-Path $env:LOCALAPPDATA 'SON'), [string]$BackupDirectory = (Join-Path $env:LOCALAPPDATA 'SON\backups'))
$ErrorActionPreference = 'Stop'; Set-StrictMode -Version Latest
if (-not (Test-Path -LiteralPath $DataRoot)) { throw "SON data directory does not exist: $DataRoot" }

$resolvedData = [IO.Path]::GetFullPath($DataRoot).TrimEnd('\')
$resolvedBackupDir = [IO.Path]::GetFullPath($BackupDirectory).TrimEnd('\')
New-Item -ItemType Directory -Force -Path $resolvedBackupDir | Out-Null

$items = @(Get-ChildItem -LiteralPath $resolvedData -Force | Where-Object {
    $full = [IO.Path]::GetFullPath($_.FullName).TrimEnd('\')
    ($full -ne $resolvedBackupDir) -and (-not $full.StartsWith("$resolvedBackupDir\", [StringComparison]::OrdinalIgnoreCase)) -and ($_.Name -ne 'backups')
})
if ($items.Count -eq 0) { throw "No backupable user data found under $resolvedData" }

$stamp = Get-Date -Format 'yyyyMMdd-HHmmss'
$archive = Join-Path $resolvedBackupDir "SON-backup-$stamp-$(([guid]::NewGuid().ToString('N')).Substring(0,6)).zip"
Compress-Archive -LiteralPath ($items | Select-Object -ExpandProperty FullName) -DestinationPath $archive -CompressionLevel Optimal
if ((Get-Item -LiteralPath $archive).Length -eq 0) { throw 'Backup archive is empty.' }

$fileCount = @(Get-ChildItem -LiteralPath $resolvedData -Recurse -File | Where-Object {
    -not [IO.Path]::GetFullPath($_.FullName).StartsWith("$resolvedBackupDir\", [StringComparison]::OrdinalIgnoreCase) -and
    ($_.FullName -notmatch '\\backups(\\|$)')
}).Count

@{
    schema_version = 1
    created_utc = (Get-Date).ToUniversalTime().ToString('o')
    source = $resolvedData
    file_count = $fileCount
    sha256 = (Get-FileHash -LiteralPath $archive -Algorithm SHA256).Hash
} | ConvertTo-Json | Set-Content "$archive.json" -Encoding UTF8

Write-Output $archive
