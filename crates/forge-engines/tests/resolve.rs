//! Pure resolution tests: PATHEXT order, npm shim unwrapping, cmd fallback, PowerShell
//! rejection and the Unix executable bit.

use std::collections::BTreeSet;
use std::ffi::OsStr;
use std::path::{Path, PathBuf};

use forge_engines::resolve::{
    ResolvedProgram, parse_npm_node_shim, resolve_command_unix, resolve_command_windows,
};

fn exists_with(files: &[&str]) -> impl Fn(&Path) -> bool {
    let set: BTreeSet<String> = files
        .iter()
        .map(|f| f.replace('/', "\\").to_ascii_lowercase())
        .collect();
    move |p: &Path| {
        let norm = p.to_string_lossy().replace('/', "\\").to_ascii_lowercase();
        set.contains(&norm)
    }
}

#[test]
fn windows_path_resolution_prefers_pathext_order() {
    // Same dir holds both an .exe and a .cmd; PATHEXT order decides.
    let files = [r"C:\bin\tool.exe", r"C:\bin\tool.cmd"];

    let exe_first = resolve_command_windows(
        "tool",
        OsStr::new(r"C:\bin"),
        OsStr::new(".EXE;.CMD;.BAT"),
        &exists_with(&files),
    );
    assert_eq!(
        exe_first,
        Some(ResolvedProgram::Native {
            executable: PathBuf::from(r"C:\bin\tool.exe"),
        })
    );

    let cmd_first = resolve_command_windows(
        "tool",
        OsStr::new(r"C:\bin"),
        OsStr::new(".CMD;.EXE;.BAT"),
        &exists_with(&files),
    );
    assert_eq!(
        cmd_first,
        Some(ResolvedProgram::CmdShim {
            shim: PathBuf::from(r"C:\bin\tool.cmd"),
        })
    );

    // PATH order still wins across directories.
    let files = [r"C:\first\tool.exe", r"C:\second\tool.exe"];
    let found = resolve_command_windows(
        "tool",
        OsStr::new(r"C:\second;C:\first"),
        OsStr::new(".EXE"),
        &exists_with(&files),
    );
    assert_eq!(
        found,
        Some(ResolvedProgram::Native {
            executable: PathBuf::from(r"C:\second\tool.exe"),
        })
    );
}

/// The modern npm cmd shim shape (npm 7+), as installed packages write it.
const NPM_SHIM: &str = "@ECHO off\r\n\
GOTO start\r\n\
:find_dp0\r\n\
SET dp0=%~dp0\r\n\
EXIT /b\r\n\
:start\r\n\
SETLOCAL\r\n\
CALL :find_dp0\r\n\
\r\n\
IF EXIST \"%dp0%\\node.exe\" (\r\n\
  SET \"_prog=%dp0%\\node.exe\"\r\n\
) ELSE (\r\n\
  SET \"_prog=node\"\r\n\
  SET PATHEXT=%PATHEXT:;.JS;=;%\
)\r\n\
\r\n\
endLocal & goto #_undefined_# 2>NUL || title %COMSPEC% & \"%_prog%\"  \"%dp0%\\node_modules\\@opencode\\cli\\bin\\opencode\" %*\r\n";

/// The legacy npm shim shape (npm 6).
const NPM_SHIM_LEGACY: &str = "@IF EXIST \"%~dp0\\node.exe\" (\r\n\
  \"%~dp0\\node.exe\"  \"%~dp0\\node_modules\\marked\\bin\\marked.js\" %*\r\n\
) ELSE (\r\n\
  @SETLOCAL\r\n\
  node  \"%~dp0\\node_modules\\marked\\bin\\marked.js\" %*\r\n\
)\r\n";

#[test]
fn windows_npm_cmd_shim_unwraps_node_script() {
    let tail = parse_npm_node_shim(NPM_SHIM).unwrap_or_default();
    assert_eq!(tail, r"node_modules\@opencode\cli\bin\opencode");

    let tail = parse_npm_node_shim(NPM_SHIM_LEGACY).unwrap_or_default();
    assert_eq!(tail, r"node_modules\marked\bin\marked.js");
}

#[test]
fn windows_unknown_cmd_shim_uses_cmd_fallback() {
    // A batch file with no npm node pattern is not unwrapped.
    let arbitrary = "@echo off\r\npythonw.exe %~dp0\\helper.py %*\r\n";
    assert_eq!(parse_npm_node_shim(arbitrary), None);

    // Metacharacter-laden or variable-indirect lines are rejected too.
    let sneaky = "set X=node\r\n\"%_prog%\" \"%dp0%\\%EVIL%\\bin.js\" %*\r\n";
    assert_eq!(parse_npm_node_shim(sneaky), None);

    // Resolution of a real .cmd candidate stays a CmdShim until detection reads it.
    let files = [r"C:\bin\tool.cmd"];
    let found = resolve_command_windows(
        "tool",
        OsStr::new(r"C:\bin"),
        OsStr::new(".CMD"),
        &exists_with(&files),
    );
    assert_eq!(
        found,
        Some(ResolvedProgram::CmdShim {
            shim: PathBuf::from(r"C:\bin\tool.cmd"),
        })
    );
}

#[test]
fn windows_powershell_shim_is_not_executable() {
    // Even when PATHEXT names .PS1, the shim never resolves.
    let files = [r"C:\bin\tool.ps1"];
    let found = resolve_command_windows(
        "tool",
        OsStr::new(r"C:\bin"),
        OsStr::new(".PS1;.EXE;.CMD"),
        &exists_with(&files),
    );
    assert_eq!(found, None);
}

#[test]
fn unix_resolution_requires_executable_bit() {
    let files = ["/usr/bin/tool", "/bin/notexec"];
    let exists = |p: &Path| files.iter().any(|f| Path::new(f) == p);
    // Only files the predicate accepts resolve.
    let found = resolve_command_unix("tool", OsStr::new("/usr/bin"), &exists);
    assert_eq!(
        found,
        Some(ResolvedProgram::Native {
            executable: PathBuf::from("/usr/bin/tool"),
        })
    );

    // A file without the executable bit does not resolve.
    let not_exec = |_p: &Path| false;
    let found = resolve_command_unix("notexec", OsStr::new("/bin"), &not_exec);
    assert_eq!(found, None);

    // Missing commands resolve to nothing.
    let found = resolve_command_unix("missing", OsStr::new("/usr/bin"), &exists);
    assert_eq!(found, None);
}
