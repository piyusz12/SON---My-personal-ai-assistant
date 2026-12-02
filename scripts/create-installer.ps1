[CmdletBinding()]
param([string]$ReleaseDirectory = (Join-Path $PSScriptRoot '..\dist\SON-V3-Release'))
$ErrorActionPreference = 'Stop'; Set-StrictMode -Version Latest
$root = (Resolve-Path (Join-Path $PSScriptRoot '..')).Path
if (-not (Test-Path (Join-Path $ReleaseDirectory 'SON.Desktop.exe'))) { throw 'Stage a release before creating the installer.' }

$iscc = $null
$cmd = Get-Command ISCC.exe -ErrorAction SilentlyContinue | Select-Object -First 1
if ($cmd -and (Test-Path $cmd.Source)) { $iscc = $cmd.Source }

if (-not $iscc) {
    $staticCandidates = @(
        (Join-Path $env:LOCALAPPDATA 'Programs\Inno Setup 6\ISCC.exe'),
        'C:\Program Files (x86)\Inno Setup 6\ISCC.exe',
        'C:\Program Files\Inno Setup 6\ISCC.exe'
    )
    $iscc = $staticCandidates | Where-Object { $_ -and (Test-Path $_) } | Select-Object -First 1
}

if (-not $iscc) {
    foreach ($regPath in @(
        'HKCU:\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\*',
        'HKLM:\SOFTWARE\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall\*',
        'HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\*'
    )) {
        $entry = Get-ItemProperty $regPath -ErrorAction SilentlyContinue | Where-Object { $_.DisplayName -match 'Inno Setup 6' } | Select-Object -First 1
        if ($entry -and $entry.InstallLocation) {
            $cand = Join-Path $entry.InstallLocation 'ISCC.exe'
            if (Test-Path $cand) { $iscc = $cand; break }
        }
    }
}

if (-not $iscc) { throw 'Inno Setup 6 is required to create the installer. Install it, then run this script again.' }

$version = (Select-String -Path (Join-Path $root 'Cargo.toml') -Pattern '^version = "([^"]+)"' | Select-Object -First 1).Matches.Groups[1].Value
$env:SON_VERSION = $version
& $iscc "/DSON_VERSION=$version" (Join-Path $root 'installer\SON.iss')
if ($LASTEXITCODE -ne 0) { throw 'Inno Setup compilation failed.' }

$installerPath = Join-Path $root 'dist\SON-V3-Setup-x64.exe'
if (-not (Test-Path $installerPath)) { throw "Expected installer was not produced: $installerPath" }

# Recompute manifest + checksums so SON-V3-Setup-x64.exe is included cleanly
& (Join-Path $PSScriptRoot 'generate-release-metadata.ps1') -ReleaseDirectory $ReleaseDirectory
Write-Output $installerPath
