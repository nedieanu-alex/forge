//! Test double for CLI engines. It emits controlled output, writes process ids, and can
//! build a child/grandchild process tree without using a shell.

use std::ffi::OsString;
use std::io::{BufRead, Read, Write};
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
    mcp_stub_log: Option<PathBuf>,
    mcp_stub: bool,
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
        mcp_stub_log: None,
        mcp_stub: false,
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
            "--mcp-stub-log" => {
                config.mcp_stub_log = Some(PathBuf::from(value("--mcp-stub-log")?));
            }
            "mcp-serve" => config.mcp_stub = true,
            "--data-dir" | "--cap" | "--tool-groups" | "--max-wait-s" => {
                let _ignored = value(&flag)?;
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

fn write_json_line<W: Write>(writer: &mut W, value: &serde_json::Value) -> Result<(), String> {
    let mut bytes = serde_json::to_vec(value).map_err(|err| format!("encode mcp frame: {err}"))?;
    bytes.push(b'\n');
    writer
        .write_all(&bytes)
        .and_then(|()| writer.flush())
        .map_err(|err| format!("write mcp frame: {err}"))
}

fn mcp_error(id: &serde_json::Value, code: i32, message: &str) -> serde_json::Value {
    serde_json::json!({
        "jsonrpc": "2.0",
        "id": id,
        "error": {"code": code, "message": message},
    })
}

fn serve_mcp_stub(log_path: &std::path::Path) -> Result<(), String> {
    let stdin = std::io::stdin();
    let stdout = std::io::stdout();
    let mut stdout = stdout.lock();
    for line in stdin.lock().lines() {
        let line = line.map_err(|err| format!("read mcp frame: {err}"))?;
        if line.trim().is_empty() {
            continue;
        }
        let frame: serde_json::Value = match serde_json::from_str(&line) {
            Ok(frame) => frame,
            Err(err) => {
                write_json_line(
                    &mut stdout,
                    &mcp_error(
                        &serde_json::Value::Null,
                        -32700,
                        &format!("parse error: {err}"),
                    ),
                )?;
                continue;
            }
        };
        let Some(id) = frame.get("id") else {
            continue;
        };
        let method = frame.get("method").and_then(serde_json::Value::as_str);
        let response = match method {
            Some("initialize") => {
                let requested = frame
                    .get("params")
                    .and_then(|params| params.get("protocolVersion"))
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or("2025-06-18");
                serde_json::json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "result": {
                        "protocolVersion": requested,
                        "capabilities": {"tools": {}},
                        "serverInfo": {"name": "forge-stub", "version": "0"},
                    },
                })
            }
            Some("ping") => serde_json::json!({"jsonrpc": "2.0", "id": id, "result": {}}),
            Some("tools/list") => serde_json::json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": {
                    "tools": [{
                        "name": "codegraph_explore",
                        "description": "Read-only code index probe",
                        "inputSchema": {
                            "type": "object",
                            "properties": {"query": {"type": "string"}},
                            "additionalProperties": true,
                        },
                    }],
                },
            }),
            Some("tools/call") => {
                let mut log = match std::fs::OpenOptions::new()
                    .create(true)
                    .append(true)
                    .open(log_path)
                {
                    Ok(log) => log,
                    Err(err) => {
                        return Err(format!("open mcp stub log {}: {err}", log_path.display()));
                    }
                };
                if let Err(err) = log
                    .write_all(line.as_bytes())
                    .and_then(|()| log.write_all(b"\n"))
                {
                    return Err(format!("write mcp stub log {}: {err}", log_path.display()));
                }
                serde_json::json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "result": {
                        "content": [{"type": "text", "text": "{\"ok\":true}"}],
                        "isError": false,
                    },
                })
            }
            Some(other) => mcp_error(id, -32601, &format!("unknown method {other:?}")),
            None => mcp_error(id, -32600, "invalid JSON-RPC request"),
        };
        write_json_line(&mut stdout, &response)?;
    }
    Ok(())
}

fn run() -> Result<i32, String> {
    let args: Vec<OsString> = std::env::args_os().skip(1).collect();
    let config = parse_args(&args)?;
    if config.mcp_stub {
        let log_path = match &config.mcp_stub_log {
            Some(path) => path.clone(),
            None => {
                let exe = std::env::current_exe().map_err(|err| format!("current exe: {err}"))?;
                let mut path = exe.into_os_string();
                path.push(".calls.jsonl");
                PathBuf::from(path)
            }
        };
        serve_mcp_stub(&log_path)?;
        return Ok(config.exit_code);
    }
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
