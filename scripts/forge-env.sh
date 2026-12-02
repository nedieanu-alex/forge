# Source before any cargo/rustup command (Git Bash on Windows):  . /g/Forge/scripts/forge-env.sh [target-dir]
# Same as forge-env.ps1: toolchain, caches and temp inside G:\Forge for this shell only.
export CARGO_HOME='G:\Forge\.toolchain\cargo'
export RUSTUP_HOME='G:\Forge\.toolchain\rustup'
export TEMP='G:\Forge\.tmp'
export TMP='G:\Forge\.tmp'
export RUSTUP_AUTO_INSTALL=0
export CODEGRAPH_TELEMETRY=0
export CARGO_TARGET_DIR="${1:-G:\\Forge\\target}"
PATH="/g/Forge/.toolchain/cargo/bin:$(printf '%s' "$PATH" | tr ':' '\n' | grep -vi -e '^/g/rust/' -e '^/g/Forge/.toolchain/cargo/bin$' | paste -sd: -)"
export PATH
mkdir -p /g/Forge/.tmp
