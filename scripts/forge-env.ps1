# Dot-source before any cargo/rustup command:  . G:\Forge\scripts\forge-env.ps1 [-TargetDir <dir>]
# Points the toolchain, caches and temp into G:\Forge for this shell only. The user's own
# environment (G:\rust, PATH in the registry) is never changed. Claude Code's settings `env`
# does not override variables the PC already sets, so this script is the source of truth.
param([string]$Root = 'G:\Forge', [string]$TargetDir)

$env:CARGO_HOME = "$Root\.toolchain\cargo"
$env:RUSTUP_HOME = "$Root\.toolchain\rustup"
$env:TEMP = "$Root\.tmp"
$env:TMP = "$Root\.tmp"
$env:RUSTUP_AUTO_INSTALL = '0'
$env:CODEGRAPH_TELEMETRY = '0'
if ($TargetDir) { $env:CARGO_TARGET_DIR = $TargetDir } else { $env:CARGO_TARGET_DIR = "$Root\target" }

$bin = "$env:CARGO_HOME\bin"
$rest = ($env:PATH -split ';') | Where-Object { $_ -and ($_.TrimEnd('\') -ne $bin) -and ($_ -notlike 'G:\rust\*') }
$env:PATH = (@($bin) + $rest) -join ';'

New-Item -ItemType Directory -Force "$Root\.tmp" | Out-Null
