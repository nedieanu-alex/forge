//! Test helper: writes this process's console state (`absent`, `hidden` or `visible`) to a file.
//! With `--sleep <pid-file> <seconds>` it instead records its pid and sleeps as a test child.

use std::process::ExitCode;
use std::time::Duration;

use forge_paths::os::{ConsoleState, console_state};

fn main() -> ExitCode {
    let mut args = std::env::args_os().skip(1);
    let Some(first) = args.next() else {
        return ExitCode::from(2);
    };
    if first == "--sleep" {
        let Some(pid_file) = args.next() else {
            return ExitCode::from(2);
        };
        let seconds = args
            .next()
            .and_then(|value| value.to_string_lossy().parse::<u64>().ok())
            .unwrap_or(30);
        if std::fs::write(pid_file, std::process::id().to_string()).is_err() {
            return ExitCode::from(1);
        }
        std::thread::sleep(Duration::from_secs(seconds));
        return ExitCode::SUCCESS;
    }
    let text = match console_state() {
        ConsoleState::Absent => "absent",
        ConsoleState::Hidden => "hidden",
        ConsoleState::Visible => "visible",
    };
    match std::fs::write(first, text) {
        Ok(()) => ExitCode::SUCCESS,
        Err(_) => ExitCode::from(1),
    }
}
