[CmdletBinding()]
param([string]$ReleaseDirectory = (Join-Path $PSScriptRoot '..\dist\SON-V3-Release'), [string]$OutputPath = (Join-Path $PSScriptRoot '..\dist\SON-V3-Portable-x64.zip'))
$ErrorActionPreference = 'Stop'; Set-StrictMode -Version Latest; $release = [IO.Path]::GetFullPath($ReleaseDirectory); $output = [IO.Path]::GetFullPath($OutputPath)
if (-not (Test-Path (Join-Path $release 'SON.Desktop.exe'))) { throw "Release directory is not staged: $release" }; $temp = Join-Path ([IO.Path]::GetTempPath()) ("son-portable-" + [guid]::NewGuid())
try { $portable = Join-Path $temp 'SON-V3-Portable'; Copy-Item $release $portable -Recurse -Force
@'
@echo off
setlocal
set "SON_ROOT_DIR=%LOCALAPPDATA%\SON-Portable"
powershell -NoProfile -ExecutionPolicy Bypass -File "%~dp0Launch-SON.ps1"
'@ | Set-Content (Join-Path $portable 'Launch-SON.bat') -Encoding ASCII
@'
$ErrorActionPreference = 'Stop'
$install = Split-Path -Parent $MyInvocation.MyCommand.Path
$root = if ($env:SON_ROOT_DIR) { $env:SON_ROOT_DIR } else { Join-Path $env:LOCALAPPDATA 'SON-Portable' }
New-Item -ItemType Directory -Force -Path $root | Out-Null
foreach ($name in 'config','skills') { $source = Join-Path $install "templates\$name"; $destination = Join-Path $root $name; if ((Test-Path $source) -and -not (Test-Path $destination)) { Copy-Item $source $destination -Recurse -Force } }
foreach ($name in 'data','memory','logs','screenshots') { New-Item -ItemType Directory -Force -Path (Join-Path $root $name) | Out-Null }
$env:SON_ROOT_DIR = $root
Start-Process -FilePath (Join-Path $install 'SON.Desktop.exe') -WorkingDirectory $install -Wait
'@ | Set-Content (Join-Path $portable 'Launch-SON.ps1') -Encoding UTF8
@'
SON V3 Portable

Run Launch-SON.bat. SON stores mutable data under %LOCALAPPDATA%\SON-Portable; the extracted folder is never written to. Ollama is optional but must be installed separately to use local models. No Python, Cargo, or Visual Studio is required.
'@ | Set-Content (Join-Path $portable 'README.txt') -Encoding UTF8
if (Test-Path $output) { Remove-Item -LiteralPath $output -Force }; Compress-Archive -Path $portable -DestinationPath $output
} finally { if (Test-Path $temp) { Remove-Item -LiteralPath $temp -Recurse -Force } }
