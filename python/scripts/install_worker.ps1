<#
.SYNOPSIS
    Installs optional dependencies for a specific SON Python worker cleanly using `uv.lock`.
#>
[CmdletBinding()]
param(
    [Parameter(Mandatory = $true)]
    [ValidateSet('document_worker', 'ai_ml_worker', 'template_worker')]
    [string]$WorkerId,
    [switch]$Offline
)

$ErrorActionPreference = 'Stop'
$groupMap = @{
    'document_worker' = 'doc'
    'ai_ml_worker'    = 'ml'
    'template_worker' = 'base'
}
$extra = $groupMap[$WorkerId]
& (Join-Path $PSScriptRoot 'setup_runtime.ps1') -Extras $extra -Offline:$Offline
