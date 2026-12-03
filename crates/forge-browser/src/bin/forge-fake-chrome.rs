//! Test helper: records its console state and argv, then exits.

use std::process::ExitCode;

use forge_paths::os::{ConsoleState, console_state};

fn main() -> ExitCode {
    let Some(out) = std::env::var_os("FORGE_FAKE_CHROME_OUT") else {
        return ExitCode::from(2);
    };
    let state = match console_state() {
        ConsoleState::Absent => "absent",
        ConsoleState::Hidden => "hidden",
        ConsoleState::Visible => "visible",
    };
    let args = std::env::args().skip(1).collect::<Vec<_>>().join("\n");
    match std::fs::write(out, format!("{state}\n{args}")) {
        Ok(()) => {
            if std::env::var_os("FORGE_FAKE_CHROME_STAY").is_some() {
                loop {
                    std::thread::sleep(std::time::Duration::from_secs(60));
                }
            }
            ExitCode::SUCCESS
        }
        Err(_) => ExitCode::from(1),
    }
}
