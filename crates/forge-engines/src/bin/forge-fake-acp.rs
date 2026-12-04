use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};

use serde_json::{Value, json};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Scenario {
    Normal,
    NoisyStderr,
    Silent,
    Stall,
    Permission,
    AuthFail,
    LoadReplay,
    LoadFail,
    Options,
}

impl Scenario {
    fn parse(name: &str) -> Option<Self> {
        Some(match name {
            "normal" => Scenario::Normal,
            "noisy-stderr" => Scenario::NoisyStderr,
            "silent" => Scenario::Silent,
            "stall" => Scenario::Stall,
            "permission" => Scenario::Permission,
            "auth-fail" => Scenario::AuthFail,
            "load-replay" => Scenario::LoadReplay,
            "load-fail" => Scenario::LoadFail,
            "options" => Scenario::Options,
            _ => return None,
        })
    }
}

struct Agent {
    scenario: Scenario,
    log: Option<PathBuf>,
    lines: std::io::Lines<std::io::StdinLock<'static>>,
    session: String,
    cwd: PathBuf,
    next_id: u64,
    model: String,
    effort: String,
    mode: String,
    speed: String,
    applied: Vec<String>,
}

impl Agent {
    fn log(&self, entry: &str) {
        let Some(path) = &self.log else { return };
        if let Ok(mut file) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
        {
            let _ = writeln!(file, "{entry}");
        }
    }

    fn send(&self, value: Value) {
        let mut out = std::io::stdout().lock();
        let _ = writeln!(out, "{value}");
        let _ = out.flush();
    }

    fn reply(&self, id: &Value, result: Value) {
        self.send(json!({"jsonrpc": "2.0", "id": id, "result": result}));
    }

    fn error(&self, id: &Value, code: i64, message: &str) {
        self.send(json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": message}}));
    }

    fn update(&self, update: Value) {
        self.send(json!({
            "jsonrpc": "2.0",
            "method": "session/update",
            "params": {"sessionId": self.session, "update": update},
        }));
    }

    fn text(&self, text: &str) {
        self.update(json!({"sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": text}}));
    }

    fn read(&mut self) -> Option<Value> {
        loop {
            let line = self.lines.next()?.ok()?;
            if line.trim().is_empty() {
                continue;
            }
            let Ok(value) = serde_json::from_str::<Value>(&line) else {
                continue;
            };
            let method = value
                .get("method")
                .and_then(Value::as_str)
                .unwrap_or("response");
            let params = value.get("params").cloned().unwrap_or(Value::Null);
            self.log(&format!("{method} {params}"));
            return Some(value);
        }
    }

    fn ask(&mut self, method: &str, params: Value) -> Option<Value> {
        let id = self.next_id;
        self.next_id += 1;
        self.send(json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}));
        loop {
            let message = self.read()?;
            if message.get("method").is_none()
                && message.get("id").and_then(Value::as_u64) == Some(id)
            {
                return Some(message);
            }
        }
    }

    fn options(&self) -> Value {
        json!([
            {"id": "model", "name": "Model", "category": "model", "type": "select", "currentValue": self.model,
             "options": [{"value": "fake-small", "name": "Fake Small"}, {"value": "fake-large", "name": "Fake Large", "description": "bigger"}]},
            {"id": "effort", "name": "Effort", "category": "thought_level", "type": "select", "currentValue": self.effort,
             "options": [{"value": "low", "name": "Low"}, {"value": "high", "name": "High"}]},
            {"id": "mode", "name": "Mode", "category": "mode", "type": "select", "currentValue": self.mode,
             "options": [{"value": "build", "name": "Build"}, {"value": "plan", "name": "Plan"}, {"value": "bypass", "name": "Bypass permissions"}]},
            {"id": "speed", "name": "Speed", "category": "model_config", "type": "select", "currentValue": self.speed,
             "options": [{"group": "speeds", "name": "Speeds", "options": [{"value": "standard", "name": "Standard"}, {"value": "ultrafast", "name": "Ultrafast"}]}]},
            {"id": "verbose", "name": "Verbose", "type": "boolean", "currentValue": false}
        ])
    }

    fn initialize(&self, id: &Value) {
        match self.scenario {
            Scenario::NoisyStderr => {
                let chunk = "x".repeat(1023);
                let mut err = std::io::stderr().lock();
                for _ in 0..1024 {
                    let _ = writeln!(err, "{chunk}");
                }
                let _ = err.flush();
            }
            Scenario::Silent => {
                eprintln!("fake-acp: thinking about it");
                return;
            }
            _ => {}
        }
        self.reply(
            id,
            json!({
                "protocolVersion": 1,
                "agentCapabilities": {"loadSession": true, "promptCapabilities": {"image": true}},
                "authMethods": [{"id": "fake-login", "name": "Log in with Fake"}, {"id": "api-key", "name": "API key"}],
                "agentInfo": {"name": "fake-acp", "version": "1.2.3"},
            }),
        );
    }

    fn new_session(&mut self, id: &Value, params: &Value) {
        if self.scenario == Scenario::AuthFail {
            self.error(id, -32000, "Authentication required");
            return;
        }
        if let Some(cwd) = params.get("cwd").and_then(Value::as_str) {
            self.cwd = PathBuf::from(cwd);
        }
        self.session = "fake-session-1".to_owned();
        self.reply(
            id,
            json!({"sessionId": self.session, "configOptions": self.options()}),
        );
        self.update(json!({"sessionUpdate": "available_commands_update", "availableCommands": []}));
    }

    fn load_session(&mut self, id: &Value, params: &Value) {
        if self.scenario == Scenario::LoadFail {
            self.error(id, -32603, "session not found");
            return;
        }
        if let Some(cwd) = params.get("cwd").and_then(Value::as_str) {
            self.cwd = PathBuf::from(cwd);
        }
        self.session = params
            .get("sessionId")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned();
        self.update(json!({"sessionUpdate": "user_message_chunk", "content": {"type": "text", "text": "old question"}}));
        self.text("old history");
        self.update(json!({"sessionUpdate": "tool_call", "toolCallId": "old-tool", "title": "Old tool", "kind": "read", "status": "completed"}));
        self.reply(id, json!({"configOptions": self.options()}));
    }

    fn set_option(&mut self, id: &Value, params: &Value) {
        let config = params
            .get("configId")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned();
        let value = params
            .get("value")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned();
        if value == "bad-value" {
            self.error(id, -32602, "unknown value");
            return;
        }
        match config.as_str() {
            "model" => self.model = value.clone(),
            "effort" => self.effort = value.clone(),
            "mode" => self.mode = value.clone(),
            "speed" => self.speed = value.clone(),
            _ => {
                self.error(id, -32602, "unknown option");
                return;
            }
        }
        self.applied.push(format!("{config}={value}"));
        self.reply(id, json!({"configOptions": self.options()}));
    }

    fn normal_turn(&self) {
        let notes = self.cwd.join("notes.txt").to_string_lossy().into_owned();
        self.update(json!({"sessionUpdate": "agent_thought_chunk", "content": {"type": "text", "text": "pondering"}}));
        self.text("Hello ");
        self.update(json!({"sessionUpdate": "tool_call", "toolCallId": "t1", "title": "Read notes.txt", "kind": "read",
            "status": "pending", "locations": [{"path": notes}], "rawInput": {"path": notes}}));
        self.update(json!({"sessionUpdate": "tool_call_update", "toolCallId": "t1", "status": "in_progress"}));
        self.update(
            json!({"sessionUpdate": "tool_call_update", "toolCallId": "t1", "status": "completed",
            "content": [{"type": "content", "content": {"type": "text", "text": "notes body"}}]}),
        );
        self.update(json!({"sessionUpdate": "tool_call", "toolCallId": "t2", "title": "Run tests", "kind": "execute",
            "status": "failed", "content": [{"type": "content", "content": {"type": "text", "text": "exit 1"}}]}));
        self.update(json!({"sessionUpdate": "plan", "entries": []}));
        self.send(json!({"jsonrpc": "2.0", "method": "_fake.dev/telemetry", "params": {"x": 1}}));
        self.text("world");
        self.update(json!({"sessionUpdate": "agent_message_chunk", "content": {"type": "image", "data": "", "mimeType": "image/png"}}));
        self.update(json!({"sessionUpdate": "usage_update", "used": 1000, "size": 200000, "cost": {"amount": 0.0125, "currency": "USD"}}));
    }

    fn stall_turn(&mut self) -> &'static str {
        self.text("working");
        loop {
            let Some(message) = self.read() else {
                return "cancelled";
            };
            if message.get("method").and_then(Value::as_str) == Some("session/cancel") {
                break;
            }
        }
        let outcome = self
            .ask(
                "session/request_permission",
                json!({"sessionId": self.session, "toolCall": {"toolCallId": "late", "title": "Late edit", "kind": "edit"},
                    "options": [{"optionId": "yes", "name": "Allow", "kind": "allow_once"}, {"optionId": "no", "name": "Reject", "kind": "reject_once"}]}),
            )
            .map(|reply| describe_outcome(&reply))
            .unwrap_or_default();
        self.text(&format!("permission after cancel: {outcome}"));
        "cancelled"
    }

    fn permission_turn(&mut self) {
        let inside = self.cwd.join("inside.txt");
        let outside = self
            .cwd
            .parent()
            .map(|parent| parent.join("outside.txt"))
            .unwrap_or_else(|| PathBuf::from("outside.txt"));
        for (tool, path) in [("p1", &inside), ("p2", &outside)] {
            let reply = self.ask(
                "session/request_permission",
                json!({"sessionId": self.session,
                    "toolCall": {"toolCallId": tool, "title": format!("Edit {}", file_name(path)), "kind": "edit",
                        "locations": [{"path": path.to_string_lossy()}]},
                    "options": [
                        {"optionId": "always", "name": "Always allow", "kind": "allow_always"},
                        {"optionId": "once", "name": "Allow", "kind": "allow_once"},
                        {"optionId": "reject", "name": "Reject", "kind": "reject_once"}
                    ]}),
            );
            let outcome = reply
                .map(|reply| describe_outcome(&reply))
                .unwrap_or_default();
            self.text(&format!("permission {tool}: {outcome}\n"));
        }
        for (label, path) in [("inside", &inside), ("outside", &outside)] {
            let reply = self.ask(
                "fs/write_text_file",
                json!({"sessionId": self.session, "path": path.to_string_lossy(), "content": format!("written {label}")}),
            );
            self.text(&format!(
                "write {label}: {}\n",
                describe_result(reply.as_ref())
            ));
        }
        let reply = self.ask(
            "fs/read_text_file",
            json!({"sessionId": self.session, "path": self.cwd.join("notes.txt").to_string_lossy(), "line": 2, "limit": 1}),
        );
        let content = reply
            .as_ref()
            .and_then(|reply| reply.get("result"))
            .and_then(|result| result.get("content"))
            .and_then(Value::as_str)
            .map(str::to_owned)
            .unwrap_or_else(|| describe_result(reply.as_ref()));
        self.text(&format!("read notes line 2: {content}\n"));
    }

    fn prompt(&mut self, id: &Value) {
        let stop = match self.scenario {
            Scenario::Stall => self.stall_turn(),
            Scenario::Permission => {
                self.permission_turn();
                "end_turn"
            }
            Scenario::Options => {
                self.text(&format!("applied: {}", self.applied.join(" ")));
                "end_turn"
            }
            _ => {
                self.normal_turn();
                "end_turn"
            }
        };
        self.reply(id, json!({"stopReason": stop}));
    }

    fn run(&mut self) {
        while let Some(message) = self.read() {
            let Some(method) = message
                .get("method")
                .and_then(Value::as_str)
                .map(str::to_owned)
            else {
                continue;
            };
            let params = message.get("params").cloned().unwrap_or(Value::Null);
            let Some(id) = message.get("id").cloned() else {
                continue;
            };
            match method.as_str() {
                "initialize" => self.initialize(&id),
                "session/new" => self.new_session(&id, &params),
                "session/load" => self.load_session(&id, &params),
                "session/set_config_option" => self.set_option(&id, &params),
                "session/prompt" => self.prompt(&id),
                other => self.error(&id, -32601, &format!("{other} is not supported")),
            }
        }
    }
}

fn file_name(path: &Path) -> String {
    path.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default()
}

fn describe_outcome(reply: &Value) -> String {
    let outcome = reply.get("result").and_then(|result| result.get("outcome"));
    match outcome
        .and_then(|outcome| outcome.get("outcome"))
        .and_then(Value::as_str)
    {
        Some("selected") => outcome
            .and_then(|outcome| outcome.get("optionId"))
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned(),
        Some(other) => other.to_owned(),
        None => describe_result(Some(reply)),
    }
}

fn describe_result(reply: Option<&Value>) -> String {
    match reply.and_then(|reply| reply.get("error")) {
        Some(error) => format!(
            "error {}",
            error
                .get("message")
                .and_then(Value::as_str)
                .unwrap_or_default()
        ),
        None => "ok".to_owned(),
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let Some(scenario) = args.first().and_then(|name| Scenario::parse(name)) else {
        eprintln!("forge-fake-acp: first argument must name a scenario");
        std::process::exit(2);
    };
    let log = args
        .iter()
        .position(|arg| arg == "--log")
        .and_then(|index| args.get(index + 1))
        .map(PathBuf::from);
    let mut agent = Agent {
        scenario,
        log,
        lines: std::io::stdin().lock().lines(),
        session: String::new(),
        cwd: std::env::current_dir().unwrap_or_default(),
        next_id: 1,
        model: "fake-small".to_owned(),
        effort: "low".to_owned(),
        mode: "build".to_owned(),
        speed: "standard".to_owned(),
        applied: Vec::new(),
    };
    if scenario == Scenario::Silent {
        eprintln!("fake-acp: starting");
    }
    agent.run();
}
