//! Test double for CLI engines. It emits controlled output, writes process ids, and can
//! build a child/grandchild process tree without using a shell.

use std::ffi::OsString;
use std::io::{Read, Write};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::Duration;

use forge_paths::os::ConsoleState;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Role {
    Parent,
    Child,
    Grandchild,
}

impl Role {
    fn name(self) -> &'static str {
        match self {
            Role::Parent => "parent",
            Role::Child => "child",
            Role::Grandchild => "grandchild",
        }
    }
}

#[derive(Debug)]
struct Config {
    role: Role,
    child: bool,
    grandchild: bool,
    emit: Vec<OsString>,
    pid_dir: Option<PathBuf>,
    sleep_ms: u64,
    parent_sleep_ms: Option<u64>,
    stderr_bytes: usize,
    exit_code: i32,
    long_line: Option<usize>,
    echo_stdin: bool,
    console_state: Option<PathBuf>,
}

fn parse_args(args: &[OsString]) -> Result<Config, String> {
    let mut config = Config {
        role: Role::Parent,
        child: false,
        grandchild: false,
        emit: Vec::new(),
        pid_dir: None,
        sleep_ms: 0,
        parent_sleep_ms: None,
        stderr_bytes: 0,
        exit_code: 0,
        long_line: None,
        echo_stdin: false,
        console_state: None,
    };
    let mut index = 0;
    while index < args.len() {
        let flag = args[index].to_string_lossy().into_owned();
        let mut value = |name: &str| -> Result<OsString, String> {
            index += 1;
            args.get(index)
                .cloned()
                .ok_or_else(|| format!("missing value for {name}"))
        };
        match flag.as_str() {
            "--role" => {
                let role = value("--role")?.to_string_lossy().into_owned();
                config.role = match role.as_str() {
                    "parent" => Role::Parent,
                    "child" => Role::Child,
                    "grandchild" => Role::Grandchild,
                    _ => return Err(format!("unknown role {role}")),
                };
            }
            "--child" => config.child = true,
            "--grandchild" => config.grandchild = true,
            "--emit" => config.emit.push(value("--emit")?),
            "--pid-dir" => config.pid_dir = Some(PathBuf::from(value("--pid-dir")?)),
            "--sleep-ms" => {
                let text = value("--sleep-ms")?.to_string_lossy().into_owned();
                config.sleep_ms = text
                    .parse()
                    .map_err(|_| format!("invalid --sleep-ms {text}"))?;
            }
            "--parent-sleep-ms" => {
                let text = value("--parent-sleep-ms")?.to_string_lossy().into_owned();
                config.parent_sleep_ms = Some(
                    text.parse()
                        .map_err(|_| format!("invalid --parent-sleep-ms {text}"))?,
                );
            }
            "--stderr-bytes" => {
                let text = value("--stderr-bytes")?.to_string_lossy().into_owned();
                config.stderr_bytes = text
                    .parse()
                    .map_err(|_| format!("invalid --stderr-bytes {text}"))?;
            }
            "--exit-code" => {
                let text = value("--exit-code")?.to_string_lossy().into_owned();
                config.exit_code = text
                    .parse()
                    .map_err(|_| format!("invalid --exit-code {text}"))?;
            }
            "--long-line" => {
                let text = value("--long-line")?.to_string_lossy().into_owned();
                config.long_line = Some(
                    text.parse()
                        .map_err(|_| format!("invalid --long-line {text}"))?,
                );
            }
            "--echo-stdin" => config.echo_stdin = true,
            "--console-state" => {
                config.console_state = Some(PathBuf::from(value("--console-state")?));
            }
            other => return Err(format!("unknown flag {other}")),
        }
        index += 1;
    }
    Ok(config)
}

fn role_args(args: &[OsString], role: Role) -> Vec<OsString> {
    let mut out = Vec::new();
    let mut skip_role = false;
    for arg in args {
        if skip_role {
            skip_role = false;
            continue;
        }
        if arg == "--role" {
            skip_role = true;
            continue;
        }
        out.push(arg.clone());
    }
    out.push(OsString::from("--role"));
    out.push(OsString::from(role.name()));
    out
}

fn spawn_descendant(args: &[OsString], role: Role) -> Result<(), String> {
    let program = std::env::current_exe().map_err(|e| format!("current exe: {e}"))?;
    let mut command = Command::new(program);
    command.args(role_args(args, role)).stdin(Stdio::null());
    command
        .spawn()
        .map(|_| ())
        .map_err(|e| format!("spawn {}: {e}", role.name()))
}

fn write_pid(config: &Config) -> Result<(), String> {
    let Some(dir) = &config.pid_dir else {
        return Ok(());
    };
    std::fs::create_dir_all(dir).map_err(|e| format!("create pid dir: {e}"))?;
    let path = dir.join(format!("{}.pid", config.role.name()));
    std::fs::write(path, std::process::id().to_string()).map_err(|e| format!("write pid: {e}"))
}

fn write_console_state(config: &Config) -> Result<(), String> {
    let Some(path) = &config.console_state else {
        return Ok(());
    };
    let state = match forge_paths::os::console_state() {
        ConsoleState::Absent => "absent",
        ConsoleState::Hidden => "hidden",
        ConsoleState::Visible => "visible",
    };
    let mut role_path = path.as_os_str().to_os_string();
    role_path.push(format!(".{}", config.role.name()));
    std::fs::write(PathBuf::from(role_path), state).map_err(|e| format!("write console state: {e}"))
}

fn emit(config: &Config) {
    let stdout = std::io::stdout();
    let mut stdout = stdout.lock();
    for item in &config.emit {
        let path = PathBuf::from(item);
        let bytes = if path.is_file() {
            std::fs::read(&path).unwrap_or_default()
        } else {
            item.as_encoded_bytes().to_vec()
        };
        let _ = stdout.write_all(&bytes);
        if !bytes.ends_with(b"\n") {
            let _ = stdout.write_all(b"\n");
        }
    }
    if let Some(size) = config.long_line {
        let mut remaining = size;
        let chunk = [b'x'; 8192];
        while remaining > 0 {
            let take = remaining.min(chunk.len());
            if stdout.write_all(&chunk[..take]).is_err() {
                return;
            }
            remaining -= take;
        }
        let _ = stdout.write_all(b"\n");
    }
    let _ = stdout.flush();
}

fn echo_stdin() {
    let mut input = Vec::new();
    if std::io::stdin().read_to_end(&mut input).is_ok() {
        let stdout = std::io::stdout();
        let mut stdout = stdout.lock();
        let _ = stdout.write_all(&input);
        let _ = stdout.flush();
    }
}

fn write_stderr(bytes: usize) {
    let stderr = std::io::stderr();
    let mut stderr = stderr.lock();
    let mut remaining = bytes;
    let chunk = [b'e'; 8192];
    while remaining > 0 {
        let take = remaining.min(chunk.len());
        if stderr.write_all(&chunk[..take]).is_err() {
            return;
        }
        remaining -= take;
    }
    let _ = stderr.flush();
}

fn run() -> Result<i32, String> {
    let args: Vec<OsString> = std::env::args_os().skip(1).collect();
    let config = parse_args(&args)?;
    write_pid(&config)?;
    write_console_state(&config)?;
    emit(&config);
    if config.echo_stdin {
        echo_stdin();
    }
    write_stderr(config.stderr_bytes);

    let descendant = match config.role {
        Role::Parent if config.child => Some(Role::Child),
        Role::Parent if config.grandchild => Some(Role::Grandchild),
        Role::Child if config.grandchild => Some(Role::Grandchild),
        _ => None,
    };
    if let Some(role) = descendant {
        spawn_descendant(&args, role)?;
    }

    let sleep_ms = if config.role == Role::Parent {
        config.parent_sleep_ms.unwrap_or(config.sleep_ms)
    } else {
        config.sleep_ms
    };
    if sleep_ms > 0 {
        std::thread::sleep(Duration::from_millis(sleep_ms));
    }
    Ok(config.exit_code)
}

fn main() {
    match run() {
        Ok(code) => std::process::exit(code),
        Err(error) => {
            eprintln!("forge-fake-engine: {error}");
            std::process::exit(70);
        }
    }
}
