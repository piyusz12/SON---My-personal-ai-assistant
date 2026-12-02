[CmdletBinding()]
param([string]$ReleaseDirectory = (Join-Path $PSScriptRoot '..\dist\SON-V3-Release'))
$ErrorActionPreference = 'Stop'; Set-StrictMode -Version Latest
$root = (Resolve-Path (Join-Path $PSScriptRoot '..')).Path; $release = [IO.Path]::GetFullPath($ReleaseDirectory); $dist = Split-Path -Parent $release
$version = (Select-String -Path (Join-Path $root 'Cargo.toml') -Pattern '^version = "([^"]+)"' | Select-Object -First 1).Matches.Groups[1].Value
$artifacts = @(); foreach ($file in Get-ChildItem $dist -File | Where-Object Name -like 'SON-V3-*') { $artifacts += [ordered]@{ name = $file.Name; size_bytes = $file.Length; sha256 = (Get-FileHash $file.FullName -Algorithm SHA256).Hash; signing_status = (Get-AuthenticodeSignature $file.FullName).Status.ToString() } }
[ordered]@{ schema_version = 1; product = 'SON V3'; version = $version; rust_backend_version = $version; wpf_version = $version; architecture = 'x64'; build_timestamp_utc = (Get-Date).ToUniversalTime().ToString('o'); required_runtime = 'Windows 11 x64; .NET runtime self-contained'; signing_status = 'unsigned (no code-signing certificate configured)'; artifacts = $artifacts } | ConvertTo-Json -Depth 5 | Set-Content (Join-Path $dist 'release-manifest.json') -Encoding UTF8
@'
SON V3 third-party notices

SON V3 is distributed under the MIT License. Runtime components include the .NET runtime (MIT), CommunityToolkit.Mvvm (MIT), Microsoft.Extensions.DependencyInjection (MIT), and Rust crates as recorded in Cargo.lock. Full Rust dependency provenance is captured in the SBOM directory. No third-party model weights are bundled.
'@ | Set-Content (Join-Path $dist 'THIRD_PARTY_NOTICES.txt') -Encoding UTF8
$sbom = Join-Path $dist 'sbom'; New-Item -ItemType Directory -Force -Path $sbom | Out-Null
Get-Content (Join-Path $root 'Cargo.lock') | Set-Content (Join-Path $sbom 'Cargo.lock') -Encoding UTF8
@{ format = 'SON release inventory'; generated_utc = (Get-Date).ToUniversalTime().ToString('o'); files = @(Get-ChildItem $release -Recurse -File | ForEach-Object { [ordered]@{ path=$_.FullName.Substring($release.Length).TrimStart('\'); size_bytes=$_.Length; sha256=(Get-FileHash $_.FullName -Algorithm SHA256).Hash } }) } | ConvertTo-Json -Depth 5 | Set-Content (Join-Path $sbom 'release-files.json') -Encoding UTF8
& (Join-Path $PSScriptRoot 'generate-checksums.ps1') -DistributionDirectory $dist
