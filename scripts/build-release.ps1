[CmdletBinding()]
param([string]$RuntimeIdentifier = 'win-x64')
$ErrorActionPreference = 'Stop'; Set-StrictMode -Version Latest; $root = (Resolve-Path (Join-Path $PSScriptRoot '..')).Path
$cargoCommand = Get-Command cargo -ErrorAction SilentlyContinue | Select-Object -First 1
$cargo = if ($cargoCommand) { $cargoCommand.Source } else { $null }
if (-not $cargo) { $candidate = Join-Path $env:USERPROFILE '.cargo\bin\cargo.exe'; if (Test-Path $candidate) { $cargo = $candidate } }
if (-not $cargo) { throw 'Cargo was not found. A release build requires the Rust toolchain on the build machine only.' }
& $cargo build --manifest-path (Join-Path $root 'Cargo.toml') --workspace --release; if ($LASTEXITCODE -ne 0) { throw 'Rust release build failed.' }
& dotnet publish (Join-Path $root 'SON.Desktop\SON.Desktop.csproj') -c Release -r $RuntimeIdentifier --self-contained true -p:PublishSingleFile=false -p:DebugType=None -o (Join-Path $root "SON.Desktop\bin\Release\net8.0-windows\$RuntimeIdentifier\publish")
if ($LASTEXITCODE -ne 0) { throw '.NET self-contained publish failed.' }
