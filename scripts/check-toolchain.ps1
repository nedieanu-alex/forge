<#
.SYNOPSIS
  Asserts the Forge build shell resolves every tool under the working folder.
  Exit 0 = ok, 1 = mismatch or missing tool (first one reported), 2 = toolchain not installed yet.
#>
[CmdletBinding()]
param([string]$Root = 'G:\Forge')

# Never let rustup download anything from a check.
$env:RUSTUP_AUTO_INSTALL = '0'

$cargoHome = Join-Path $Root '.toolchain\cargo'
$rustupHome = Join-Path $Root '.toolchain\rustup'
$tmpRoot = Join-Path $Root '.tmp'
$cargoBin = Join-Path $cargoHome 'bin'

function Fail([string]$Message) {
    Write-Host "FAIL: $Message" -ForegroundColor Red
    exit 1
}

function Test-Under([string]$Path, [string]$Base) {
    if ([string]::IsNullOrEmpty($Path)) { return $false }
    $p = $Path.TrimEnd('\') + '\'
    $b = $Base.TrimEnd('\') + '\'
    return $p.StartsWith($b, [System.StringComparison]::OrdinalIgnoreCase)
}

function Assert-Equal([string]$Name, [string]$Expected) {
    $actual = [Environment]::GetEnvironmentVariable($Name)
    if ([string]::IsNullOrEmpty($actual) -or $actual.TrimEnd('\') -ine $Expected.TrimEnd('\')) {
        Fail "`$env:$Name is '$actual', expected '$Expected'"
    }
    Write-Host "ok   $Name = $actual"
}

function Assert-UnderRoot([string]$Name, [string]$Base) {
    $actual = [Environment]::GetEnvironmentVariable($Name)
    if (-not (Test-Under $actual $Base)) { Fail "`$env:$Name is '$actual', expected a path under '$Base'" }
    Write-Host "ok   $Name = $actual"
}

Assert-Equal 'CARGO_HOME' $cargoHome
Assert-Equal 'RUSTUP_HOME' $rustupHome
Assert-UnderRoot 'TEMP' $tmpRoot
Assert-UnderRoot 'TMP' $tmpRoot
Assert-UnderRoot 'CARGO_TARGET_DIR' $Root

if (-not (Test-Path -LiteralPath (Join-Path $cargoBin 'cargo.exe'))) {
    Write-Host "toolchain not installed yet ($cargoBin\cargo.exe is missing)" -ForegroundColor Yellow
    exit 2
}

foreach ($tool in 'cargo', 'rustup', 'rustc') {
    $cmd = Get-Command $tool -ErrorAction SilentlyContinue | Select-Object -First 1
    if ($null -eq $cmd) { Fail "'$tool' not found on PATH" }
    if (-not (Test-Under $cmd.Source $cargoBin)) { Fail "'$tool' resolves to '$($cmd.Source)', expected under '$cargoBin'" }
    Write-Host "ok   $tool -> $($cmd.Source)"
}

function Invoke-Show([string]$Name, [scriptblock]$Run) {
    Write-Host "---- $Name"
    & $Run
    if ($LASTEXITCODE -ne 0) { Fail "$Name failed (exit $LASTEXITCODE)" }
}

Invoke-Show 'rustup show home' { rustup show home }
Invoke-Show 'rustc -Vv' { rustc -Vv }
Invoke-Show 'cargo -V' { cargo -V }
Invoke-Show 'cargo nextest --version' { cargo nextest --version }
Invoke-Show 'cargo deny --version' { cargo deny --version }

Write-Host 'toolchain check passed' -ForegroundColor Green
exit 0
