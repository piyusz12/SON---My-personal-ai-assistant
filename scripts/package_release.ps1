# Compatibility entry point retained for existing documentation and CI.
& (Join-Path $PSScriptRoot 'package-release.ps1') @args
exit $LASTEXITCODE
