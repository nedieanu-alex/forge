//! Test helper for contained-process behavior. It never uses a shell.

use std::io::{self, Write};
use std::process::{Command, ExitCode, Stdio};
use std::thread::sleep;
use std::time::Duration;

fn main() -> ExitCode {
    let mut args = std::env::args_os();
    let _program = args.next();
    let Some(mode) = args.next() else {
        return ExitCode::from(2);
    };
    let rest: Vec<_> = args.collect();
    match mode.to_str() {
        Some("echo-args") => echo_args(&rest),
        Some("echo-env") => echo_env(&rest),
        Some("cat") => cat(),
        Some("exit") => exit_with(&rest),
        Some("sleep") => sleep_forever(),
        Some("spawn-sleep") => spawn_sleep(&rest),
        Some("spawn-probe") => spawn_probe(&rest),
        _ => ExitCode::from(2),
    }
}

fn echo_args(args: &[std::ffi::OsString]) -> ExitCode {
    let mut out = io::stdout().lock();
    if writeln!(out, "{}", args.len()).is_err() {
        return ExitCode::from(1);
    }
    for arg in args {
        if writeln!(out, "{}", arg.to_string_lossy()).is_err() {
            return ExitCode::from(1);
        }
    }
    ExitCode::SUCCESS
}

fn echo_env(names: &[std::ffi::OsString]) -> ExitCode {
    let mut out = io::stdout().lock();
    for name in names {
        let value = std::env::var_os(name).unwrap_or_default();
        if writeln!(out, "{}", value.to_string_lossy()).is_err() {
            return ExitCode::from(1);
        }
    }
    ExitCode::SUCCESS
}

fn cat() -> ExitCode {
    let mut input = io::stdin().lock();
    let mut output = io::stdout().lock();
    match io::copy(&mut input, &mut output) {
        Ok(_) => ExitCode::SUCCESS,
        Err(_) => ExitCode::from(1),
    }
}

fn exit_with(args: &[std::ffi::OsString]) -> ExitCode {
    let code = args
        .first()
        .and_then(|arg| arg.to_str())
        .and_then(|text| text.parse::<u8>().ok())
        .unwrap_or(2);
    ExitCode::from(code)
}

fn sleep_forever() -> ExitCode {
    loop {
        sleep(Duration::from_millis(50));
    }
}

fn spawn_sleep(args: &[std::ffi::OsString]) -> ExitCode {
    let Some(pid_file) = args.first() else {
        return ExitCode::from(2);
    };
    let Ok(exe) = std::env::current_exe() else {
        return ExitCode::from(1);
    };
    let mut cmd = Command::new(exe);
    cmd.arg("sleep")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    forge_paths::os::hide_child_console(&mut cmd);
    let mut child = match cmd.spawn() {
        Ok(child) => child,
        Err(_) => return ExitCode::from(1),
    };
    if std::fs::write(pid_file, child.id().to_string()).is_err() {
        let _ = child.kill();
        return ExitCode::from(1);
    }
    sleep_forever()
}

fn spawn_probe(args: &[std::ffi::OsString]) -> ExitCode {
    if args.len() != 2 {
        return ExitCode::from(2);
    }
    let mut cmd = Command::new(&args[0]);
    cmd.arg(&args[1])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    forge_paths::os::hide_child_console(&mut cmd);
    match cmd.status() {
        Ok(status) if status.success() => ExitCode::SUCCESS,
        Ok(_) => ExitCode::from(1),
        Err(_) => ExitCode::from(1),
    }
}
