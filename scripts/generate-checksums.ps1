[CmdletBinding()]
param([string]$DistributionDirectory = (Join-Path $PSScriptRoot '..\dist'))
$ErrorActionPreference = 'Stop'; Set-StrictMode -Version Latest
$dist = [IO.Path]::GetFullPath($DistributionDirectory); if (-not (Test-Path $dist)) { throw "Missing distribution directory: $dist" }
$files = Get-ChildItem -LiteralPath $dist -Recurse -File | Where-Object { $_.Name -notin 'SHA256SUMS.txt','release-manifest.json' } | Sort-Object FullName
$rows = foreach ($file in $files) { "{0} *{1}" -f (Get-FileHash -LiteralPath $file.FullName -Algorithm SHA256).Hash.ToLowerInvariant(), $file.FullName.Substring($dist.Length).TrimStart('\') }
$rows | Set-Content -LiteralPath (Join-Path $dist 'SHA256SUMS.txt') -Encoding ASCII
