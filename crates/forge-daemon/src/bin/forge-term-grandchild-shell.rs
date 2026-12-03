//! Test helper shell: immediately spawns the console probe as a long-lived child, then stays
//! alive so terminal-close tests can prove the whole tree was contained from creation.

use std::process::ExitCode;
use std::time::Duration;

fn main() -> ExitCode {
    let exe = match std::env::current_exe() {
        Ok(exe) => exe,
        Err(_) => return ExitCode::from(2),
    };
    let Some(dir) = exe.parent() else {
        return ExitCode::from(2);
    };
    let probe = dir.join(if cfg!(windows) {
        "forge-term-console-probe.exe"
    } else {
        "forge-term-console-probe"
    });
    let mut command = std::process::Command::new(probe);
    command.args(["--sleep", "grandchild.pid", "30"]);
    forge_paths::os::hide_child_console(&mut command);
    let spawned = command.spawn();
    if let Err(err) = spawned {
        let _ = std::fs::write("grandchild-shell-error", err.to_string());
        return ExitCode::from(1);
    }
    std::thread::sleep(Duration::from_secs(30));
    ExitCode::SUCCESS
}
