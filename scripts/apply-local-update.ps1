[CmdletBinding(SupportsShouldProcess, ConfirmImpact = 'High')]
param(
    [Parameter(Mandatory)][string]$Package,
    [Parameter(Mandatory)][string]$ExpectedSha256,
    [string]$ManifestPath,
    [string]$InstallDirectory = (Join-Path $env:LOCALAPPDATA 'Programs\SON V3'),
    [string]$DataRoot = (Join-Path $env:LOCALAPPDATA 'SON'),
    [switch]$Execute,
    [switch]$AllowUnsigned,
    [switch]$Force
)
$ErrorActionPreference = 'Stop'; Set-StrictMode -Version Latest

if (-not (Test-Path -LiteralPath $Package)) { throw "Package not found: $Package" }
$pkgItem = Get-Item -LiteralPath $Package
if ($pkgItem.Length -le 0) { throw "Update package is empty/incomplete (0 bytes): $Package" }

$actual = (Get-FileHash -LiteralPath $Package -Algorithm SHA256).Hash.ToUpperInvariant()
$expectedNorm = $ExpectedSha256.Trim().ToUpperInvariant()
if ($actual -ne $expectedNorm) {
    throw "Update package SHA-256 mismatch ($actual != $expectedNorm)."
}

# Validate optional or sibling manifest JSON cleanly
$mf = if ($ManifestPath) { $ManifestPath } elseif (Test-Path -LiteralPath "$Package.json") { "$Package.json" } else { $null }
if ($mf) {
    if (-not (Test-Path -LiteralPath $mf)) { throw "Update manifest not found: $mf" }
    try {
        $manifest = Get-Content -LiteralPath $mf -Raw | ConvertFrom-Json
    } catch {
        throw "Invalid JSON in update manifest: $mf"
    }
    if (-not $manifest.PSObject.Properties['schema_version'] -or -not $manifest.PSObject.Properties['version']) {
        throw "Invalid update manifest schema (missing schema_version or version): $mf"
    }
    if ($manifest.PSObject.Properties['sha256'] -and ($manifest.sha256.ToString().Trim().ToUpperInvariant() -ne $actual)) {
        throw "Manifest SHA-256 does not match update package."
    }
}

# Check Authenticode signature honestly without faking publisher trust
$signature = Get-AuthenticodeSignature -FilePath $Package
if ($signature.Status -eq 'Valid') {
    Write-Output "Signature: Valid ($($signature.SignerCertificate.Subject))"
} elseif ($signature.Status -eq 'NotSigned') {
    if (-not $AllowUnsigned) {
        throw "Update package is unsigned (NotSigned). Pass -AllowUnsigned after verifying out-of-band SHA-256."
    }
    Write-Warning "Update package is unsigned (NotSigned); proceeding solely on verified SHA-256."
} else {
    throw "Package signature is invalid/untrusted: $($signature.Status)"
}

if ($Force) { $ConfirmPreference = 'None' }
if (-not $PSCmdlet.ShouldProcess($InstallDirectory, 'Apply verified local update')) { return }

if (-not $Execute) {
    Write-Host 'Package validated. Run with -Execute after closing SON to perform transactional replacement with rollback.'
    return
}

# Pre-update user data safety backup (if user data exists)
$resolvedData = [IO.Path]::GetFullPath($DataRoot)
if (Test-Path -LiteralPath $resolvedData) {
    $hasData = @(Get-ChildItem -LiteralPath $resolvedData -Force | Where-Object Name -ne 'backups').Count -gt 0
    if ($hasData) {
        & (Join-Path $PSScriptRoot 'backup-user-data.ps1') -DataRoot $resolvedData | Out-Null
    }
}

# Snapshot existing install directory cleanly for rollback in case installer fails/aborts
$resolvedInstall = [IO.Path]::GetFullPath($InstallDirectory)
$installBackup = $null
if (Test-Path -LiteralPath $resolvedInstall) {
    $installBackup = "$resolvedInstall.rollback-" + [guid]::NewGuid().ToString('N').Substring(0,8)
    Copy-Item -LiteralPath $resolvedInstall -Destination $installBackup -Recurse -Force
}

try {
    if ($pkgItem.Extension -eq '.exe') {
        $proc = Start-Process -FilePath $Package -ArgumentList "/VERYSILENT /SUPPRESSMSGBOXES /NORESTART /CURRENTUSER /DIR=`"$resolvedInstall`"" -Wait -PassThru
        if ($proc.ExitCode -ne 0) {
            throw "Installer exited with non-zero code $($proc.ExitCode)."
        }
    } else {
        throw "Unsupported local update package extension: $($pkgItem.Extension)"
    }
    if ($installBackup -and (Test-Path -LiteralPath $installBackup)) {
        Remove-Item -LiteralPath $installBackup -Recurse -Force -ErrorAction SilentlyContinue
    }
} catch {
    if ($installBackup -and (Test-Path -LiteralPath $installBackup)) {
        if (Test-Path -LiteralPath $resolvedInstall) {
            Remove-Item -LiteralPath $resolvedInstall -Recurse -Force -ErrorAction SilentlyContinue
        }
        Move-Item -LiteralPath $installBackup -Destination $resolvedInstall -Force
    }
    throw "Update aborted and rolled back to previous installation: $($_.Exception.Message)"
}
