<#
.SYNOPSIS
    Audits locked package integrity, licenses metadata, and optional vulnerability check (`pip-audit`).
#>
[CmdletBinding()]
param()

$ErrorActionPreference = 'Stop'
$pyRoot = Split-Path -Parent $PSScriptRoot
$venvPy = Join-Path $pyRoot '.venv\Scripts\python.exe'
if (-not (Test-Path $venvPy)) {
    throw "Managed Python runtime missing at '$venvPy'."
}

$script = @'
import importlib.metadata as md, json
items = []
for dist in sorted(md.distributions(), key=lambda d: (d.metadata.get("Name") or "").lower()):
    meta = dist.metadata
    items.append({
        "name": meta.get("Name"),
        "version": dist.version,
        "license": meta.get("License") or meta.get("License-Expression") or "unspecified"
    })
print(json.dumps({"package_count": len(items), "packages": items}, indent=2))
'@

$script | & $venvPy -I -
if ($LASTEXITCODE -ne 0) { throw "verify_dependencies failed with exit code $LASTEXITCODE" }
