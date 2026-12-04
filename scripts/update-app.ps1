param(
    [string]$Source = (Join-Path $PSScriptRoot '..\target\lead\release\forge.exe')
)

$ErrorActionPreference = 'Stop'
$root = Resolve-Path (Join-Path $PSScriptRoot '..')
$appDir = Join-Path $root '.app'
$target = Join-Path $appDir 'forge.exe'

if (-not (Test-Path $Source)) {
    Write-Error "No build at $Source. Build first: cargo build --release -p forge-app"
}

$running = Get-Process -Name forge -ErrorAction SilentlyContinue |
    Where-Object { $_.Path -and ([IO.Path]::GetFullPath($_.Path) -ieq [IO.Path]::GetFullPath($target)) }
if ($running) {
    Write-Error "Forge is running from $target. Close it (and wait for its background service to stop), then run this again."
}

New-Item -ItemType Directory -Force -Path $appDir | Out-Null
Copy-Item -LiteralPath $Source -Destination $target -Force
$built = (Get-Item $target).LastWriteTime
Write-Output "Updated $target (build from $built)."
