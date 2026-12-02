//! Test helper: writes the console state of this process (`absent`, `hidden` or `visible`)
//! to the file given as the only argument. Used to prove a fenced grandchild has no visible
//! console window.

use std::process::ExitCode;

use forge_paths::os::{ConsoleState, console_state};

fn main() -> ExitCode {
    let Some(out) = std::env::args_os().nth(1) else {
        return ExitCode::from(2);
    };
    let text = match console_state() {
        ConsoleState::Absent => "absent",
        ConsoleState::Hidden => "hidden",
        ConsoleState::Visible => "visible",
    };
    match std::fs::write(out, text) {
        Ok(()) => ExitCode::SUCCESS,
        Err(_) => ExitCode::from(1),
    }
}
