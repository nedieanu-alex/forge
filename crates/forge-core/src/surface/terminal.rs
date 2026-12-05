use std::path::{Component, Path, PathBuf};

use serde_json::{Value, json};

use super::ansi::plain_lines;
use super::catalogue::{ReadFormat, cut, echo, input_project, int_param, unexpected_reply};
use super::error::{SurfaceError, SurfaceErrorCode};
use super::exposure::Exposure;
use super::schema::{Prop, Schema, Ty};
use super::spec::{
    ActOutcome, ActionSpec, BindCtx, Class, EventSpec, ReadOutcome, RenderCtx, ResourceSpec, Scope,
    Undo,
};
use crate::ipc::{Reply, Request};
use crate::ipc_term::{
    TermBytes, TermId, TermInfo, TermKind, TermReply, TermRequest, TermSize, TermSpec,
};
use crate::{Event, ProjectId, SessionId};

pub const FEATURE: &str = "terminal";
pub const TERMINALS: &str = "terminals";
pub const TERMINAL: &str = "terminal";
pub const TERMINAL_OUTPUT: &str = "terminal.output";
pub const TERMINAL_RUN: &str = "terminal.run";
pub const TERMINAL_OPEN: &str = "terminal.open";
pub const TERMINAL_INPUT: &str = "terminal.input";
pub const TERMINAL_CLOSE: &str = "terminal.close";

pub const TERMINAL_EXITED: &str = "terminal.exited";

pub const EXPOSE_LIST: Exposure = Exposure::Resource(TERMINALS);
pub const EXPOSE_STATE: Exposure = Exposure::Resource(TERMINAL);
pub const EXPOSE_OUTPUT: Exposure = Exposure::Resource(TERMINAL_OUTPUT);
pub const EXPOSE_RUN: Exposure = Exposure::Action(TERMINAL_RUN);
pub const EXPOSE_OPEN: Exposure = Exposure::Action(TERMINAL_OPEN);
pub const EXPOSE_INPUT: Exposure = Exposure::Action(TERMINAL_INPUT);
pub const EXPOSE_CLOSE: Exposure = Exposure::Action(TERMINAL_CLOSE);

pub const LATER: &[&str] = &[];

pub const DEFAULT_LINES: usize = 40;
pub const TEXT_CAP_BYTES: usize = 8_000;
pub const LINE_CHARS: usize = 300;
pub const TERM_SIZE: TermSize = TermSize {
    cols: 120,
    rows: 40,
};
const ENTER: &str = "\r";
const ECHO_CHARS: usize = 80;

const PROJECT: Prop = Prop {
    name: "project",
    ty: Ty::Int {
        min: i64::MIN,
        max: i64::MAX,
    },
    required: false,
    help: "project id; default this project",
};

const TERMINAL_ID: Prop = Prop {
    name: "terminal",
    ty: Ty::Int {
        min: 1,
        max: i64::MAX,
    },
    required: true,
    help: "terminal id from terminals",
};

const CWD: Prop = Prop {
    name: "cwd",
    ty: Ty::Str { max_len: 1024 },
    required: false,
    help: "folder inside the project, relative; default the project folder",
};

const RUN_ERRORS: &[SurfaceErrorCode] = &[
    SurfaceErrorCode::BadInput,
    SurfaceErrorCode::NotAllowed,
    SurfaceErrorCode::NeedsGrant,
    SurfaceErrorCode::NotFound,
    SurfaceErrorCode::Unavailable,
];

const WRITE_ERRORS: &[SurfaceErrorCode] = &[
    SurfaceErrorCode::BadInput,
    SurfaceErrorCode::NotAllowed,
    SurfaceErrorCode::NeedsGrant,
    SurfaceErrorCode::NotFound,
];

pub static RESOURCES: [ResourceSpec; 3] = [
    ResourceSpec {
        id: TERMINALS,
        feature: FEATURE,
        help: "Forge terminals here: id, kind, running or exit, opener",
        scope: Scope::Project,
        params: Schema { props: &[PROJECT] },
        fields: &["id", "kind", "state", "exit_code", "opened_by"],
        bind: bind_terminals,
        render: render_terminals,
    },
    ResourceSpec {
        id: TERMINAL,
        feature: FEATURE,
        help: "one terminal's state and exit code",
        scope: Scope::Project,
        params: Schema {
            props: &[TERMINAL_ID],
        },
        fields: &["id", "kind", "state", "exit_code", "opened_by"],
        bind: bind_state,
        render: render_state,
    },
    ResourceSpec {
        id: TERMINAL_OUTPUT,
        feature: FEATURE,
        help: "a terminal's last lines as plain text, optionally filtered",
        scope: Scope::Project,
        params: Schema {
            props: &[
                TERMINAL_ID,
                Prop {
                    name: "lines",
                    ty: Ty::Int { min: 1, max: 400 },
                    required: false,
                    help: "last lines to return, default 40",
                },
                Prop {
                    name: "grep",
                    ty: Ty::Str { max_len: 80 },
                    required: false,
                    help: "keep only lines containing this text, any case",
                },
            ],
        },
        fields: &["terminal", "total_lines", "matching", "lines"],
        bind: bind_output,
        render: render_output,
    },
];

pub static ACTIONS: [ActionSpec; 4] = [
    ActionSpec {
        id: TERMINAL_RUN,
        feature: FEATURE,
        help: "run a command in a Forge terminal the user sees; outlives your turn",
        class: Class::Write,
        scope: Scope::Project,
        input: Schema {
            props: &[
                Prop {
                    name: "command",
                    ty: Ty::Str { max_len: 2000 },
                    required: true,
                    help: "command line; for quick commands use your own shell",
                },
                CWD,
            ],
        },
        output: "terminal id",
        example: r#"{"command":"cargo test -p forge-ui"}"#,
        errors: RUN_ERRORS,
        undo: Undo::None,
        bind: bind_run,
        render: render_run,
        self_service: false,
        person: None,
    },
    ActionSpec {
        id: TERMINAL_OPEN,
        feature: FEATURE,
        help: "open an interactive shell in a Forge terminal",
        class: Class::Write,
        scope: Scope::Project,
        input: Schema { props: &[CWD] },
        output: "terminal id",
        example: "{}",
        errors: RUN_ERRORS,
        undo: Undo::None,
        bind: bind_open,
        render: render_open,
        self_service: false,
        person: None,
    },
    ActionSpec {
        id: TERMINAL_INPUT,
        feature: FEATURE,
        help: "type into a terminal you opened",
        class: Class::Write,
        scope: Scope::Project,
        input: Schema {
            props: &[
                TERMINAL_ID,
                Prop {
                    name: "text",
                    ty: Ty::Str { max_len: 4096 },
                    required: true,
                    help: "text to type",
                },
                Prop {
                    name: "enter",
                    ty: Ty::Bool,
                    required: false,
                    help: "press Enter after the text",
                },
            ],
        },
        output: "written",
        example: r#"{"terminal":7,"text":"ls","enter":true}"#,
        errors: WRITE_ERRORS,
        undo: Undo::None,
        bind: bind_input,
        render: render_input,
        self_service: false,
        person: None,
    },
    ActionSpec {
        id: TERMINAL_CLOSE,
        feature: FEATURE,
        help: "close a terminal you opened and stop its processes",
        class: Class::Write,
        scope: Scope::Project,
        input: Schema {
            props: &[TERMINAL_ID],
        },
        output: "closed",
        example: r#"{"terminal":7}"#,
        errors: WRITE_ERRORS,
        undo: Undo::None,
        bind: bind_close,
        render: render_close,
        self_service: false,
        person: None,
    },
];

pub static EVENTS: [EventSpec; 1] = [EventSpec {
    topic: TERMINAL_EXITED,
    feature: FEATURE,
    help: "a terminal in this project exited",
    hub_kind: "term.exited",
    render: render_exited,
}];

fn refuse(code: SurfaceErrorCode, message: String, next: Option<String>) -> SurfaceError {
    SurfaceError {
        code,
        message,
        valid: Vec::new(),
        example: None,
        next,
    }
}

fn target(input: &Value, ctx: &BindCtx) -> ProjectId {
    input_project(input).unwrap_or(ctx.project)
}

fn terminal_id(input: &Value, id: &str) -> Result<TermId, SurfaceError> {
    int_param(input, "terminal")
        .and_then(|n| u64::try_from(n).ok())
        .filter(|n| *n > 0)
        .map(TermId)
        .ok_or_else(|| {
            refuse(
                SurfaceErrorCode::BadInput,
                format!("`{id}` needs `terminal`, the id from the terminals resource"),
                Some("forge_read(\"terminals\")".to_owned()),
            )
        })
}

pub fn project_cwd(root: &Path, cwd: Option<&str>) -> Result<PathBuf, SurfaceError> {
    let Some(raw) = cwd.map(str::trim).filter(|c| !c.is_empty()) else {
        return Ok(root.to_path_buf());
    };
    let outside = || {
        refuse(
            SurfaceErrorCode::NotAllowed,
            format!("cwd `{}` is outside the project", cut(raw, 80)),
            Some(
                "give a folder inside the project as a relative path without `..`, or leave cwd out"
                    .to_owned(),
            ),
        )
    };
    if raw.starts_with(['/', '\\']) {
        return Err(outside());
    }
    let mut joined = root.to_path_buf();
    for part in Path::new(raw).components() {
        match part {
            Component::Normal(name) => joined.push(name),
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return Err(outside());
            }
        }
    }
    Ok(joined)
}

fn open_request(
    input: &Value,
    ctx: &BindCtx,
    kind: TermKind,
    command: Option<String>,
) -> Result<Request, SurfaceError> {
    let cwd = project_cwd(&ctx.root, input.get("cwd").and_then(Value::as_str))?;
    Ok(Request::Term {
        request: TermRequest::Open {
            spec: TermSpec {
                project: ctx.project,
                cwd,
                kind,
                size: TERM_SIZE,
                command,
                opened_by: ctx.caller,
            },
        },
    })
}

fn bind_run(input: &Value, ctx: &BindCtx) -> Result<Request, SurfaceError> {
    let command = input
        .get("command")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|c| !c.is_empty())
        .ok_or_else(|| {
            refuse(
                SurfaceErrorCode::BadInput,
                format!("`{TERMINAL_RUN}` needs a non-empty `command`"),
                Some(format!(
                    "forge_do(\"{TERMINAL_RUN}\", {})",
                    ACTIONS[0].example
                )),
            )
        })?;
    open_request(input, ctx, TermKind::Task, Some(command.to_owned()))
}

fn bind_open(input: &Value, ctx: &BindCtx) -> Result<Request, SurfaceError> {
    open_request(input, ctx, TermKind::Shell, None)
}

fn bind_input(input: &Value, _ctx: &BindCtx) -> Result<Request, SurfaceError> {
    let terminal = terminal_id(input, TERMINAL_INPUT)?;
    let mut data = input
        .get("text")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned();
    if input.get("enter").and_then(Value::as_bool) == Some(true) {
        data.push_str(ENTER);
    }
    if data.is_empty() {
        return Err(refuse(
            SurfaceErrorCode::BadInput,
            format!("`{TERMINAL_INPUT}` has nothing to type"),
            Some(format!(
                "give `text`, or `enter`: true; forge_do(\"{TERMINAL_INPUT}\", {})",
                ACTIONS[2].example
            )),
        ));
    }
    Ok(Request::Term {
        request: TermRequest::Input {
            terminal,
            data: TermBytes::new(data.into_bytes()),
        },
    })
}

fn bind_close(input: &Value, _ctx: &BindCtx) -> Result<Request, SurfaceError> {
    Ok(Request::Term {
        request: TermRequest::Close {
            terminal: terminal_id(input, TERMINAL_CLOSE)?,
        },
    })
}

fn bind_terminals(params: &Value, ctx: &BindCtx) -> Result<Request, SurfaceError> {
    Ok(Request::Term {
        request: TermRequest::List {
            project: target(params, ctx),
        },
    })
}

fn bind_state(params: &Value, _ctx: &BindCtx) -> Result<Request, SurfaceError> {
    Ok(Request::Term {
        request: TermRequest::State {
            terminal: terminal_id(params, TERMINAL)?,
        },
    })
}

fn bind_output(params: &Value, _ctx: &BindCtx) -> Result<Request, SurfaceError> {
    Ok(Request::Term {
        request: TermRequest::Snapshot {
            terminal: terminal_id(params, TERMINAL_OUTPUT)?,
        },
    })
}

fn kind_name(kind: TermKind) -> &'static str {
    match kind {
        TermKind::Shell => "shell",
        TermKind::DevServer => "dev",
        TermKind::Task => "task",
    }
}

fn state_text(info: &TermInfo) -> String {
    match &info.exit {
        None if info.running => "running".to_owned(),
        None => "idle".to_owned(),
        Some(exit) => match (&exit.code, &exit.signal) {
            (Some(code), _) => format!("exited {code}"),
            (None, Some(signal)) => format!("exited by signal {}", cut(signal, 20)),
            (None, None) => "exited".to_owned(),
        },
    }
}

fn opener_text(opened_by: Option<SessionId>, caller: Option<SessionId>) -> String {
    match (opened_by, caller) {
        (None, _) => "the user's".to_owned(),
        (Some(opener), Some(me)) if opener == me => "opened by you".to_owned(),
        (Some(opener), _) => format!("opened by session #{}", opener.0),
    }
}

fn terminal_line(info: &TermInfo, caller: Option<SessionId>) -> String {
    let shell = info
        .shell
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or_default();
    let what = match info.kind {
        TermKind::Shell => format!("shell {}", cut(shell, 20)),
        TermKind::DevServer | TermKind::Task => kind_name(info.kind).to_owned(),
    };
    format!(
        "#{} {what} · {} · {}",
        info.id.0,
        state_text(info),
        opener_text(info.opened_by, caller)
    )
}

fn terminal_data(info: &TermInfo) -> Value {
    json!({
        "id": info.id.0,
        "project": info.project.0,
        "kind": kind_name(info.kind),
        "state": state_text(info),
        "running": info.running,
        "exit_code": info.exit.as_ref().and_then(|e| e.code),
        "opened_by": info.opened_by.map(|s| s.0),
    })
}

fn render_terminals(
    reply: Reply,
    params: &Value,
    ctx: &RenderCtx,
) -> Result<ReadOutcome, SurfaceError> {
    let Reply::Term {
        reply: TermReply::Listed { mut terminals },
    } = reply
    else {
        return Err(unexpected_reply(TERMINALS));
    };
    terminals.sort_by_key(|t| t.id);
    let project = input_project(params)
        .or(ctx.only_project)
        .or_else(|| terminals.first().map(|t| t.project));
    let mut text = match project {
        Some(project) => format!("{TERMINALS} · project {} · rev {}", project.0, ctx.rev),
        None => format!("{TERMINALS} · rev {}", ctx.rev),
    };
    if terminals.is_empty() {
        text.push_str("\nno terminals open");
    }
    for info in &terminals {
        text.push('\n');
        text.push_str(&terminal_line(info, ctx.caller));
    }
    let data = json!({
        "project": project.map(|p| p.0),
        "rows": terminals.iter().map(terminal_data).collect::<Vec<_>>(),
    });
    if ReadFormat::of(params) == ReadFormat::Json {
        text = data.to_string();
    }
    Ok(ReadOutcome {
        text,
        data,
        rev: ctx.rev,
        more: None,
    })
}

fn render_state(
    reply: Reply,
    params: &Value,
    ctx: &RenderCtx,
) -> Result<ReadOutcome, SurfaceError> {
    let Reply::Term {
        reply: TermReply::State { terminal },
    } = reply
    else {
        return Err(unexpected_reply(TERMINAL));
    };
    let data = terminal_data(&terminal);
    let text = if ReadFormat::of(params) == ReadFormat::Json {
        data.to_string()
    } else {
        format!(
            "{TERMINAL} · project {} · rev {}\n{}",
            terminal.project.0,
            ctx.rev,
            terminal_line(&terminal, ctx.caller)
        )
    };
    Ok(ReadOutcome {
        text,
        data,
        rev: ctx.rev,
        more: None,
    })
}

fn thousands(n: usize) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

fn render_output(
    reply: Reply,
    params: &Value,
    ctx: &RenderCtx,
) -> Result<ReadOutcome, SurfaceError> {
    let Reply::Term {
        reply: TermReply::Snapshot { terminal, data, .. },
    } = reply
    else {
        return Err(unexpected_reply(TERMINAL_OUTPUT));
    };
    let mut all = plain_lines(data.as_slice());
    while all.last().is_some_and(String::is_empty) {
        all.pop();
    }
    let total = all.len();
    let grep = params
        .get("grep")
        .and_then(Value::as_str)
        .filter(|g| !g.is_empty());
    if let Some(needle) = grep {
        let needle = needle.to_lowercase();
        all.retain(|line| line.to_lowercase().contains(&needle));
    }
    let matching = all.len();
    let want = int_param(params, "lines")
        .and_then(|n| usize::try_from(n).ok())
        .unwrap_or(DEFAULT_LINES)
        .clamp(1, 400);
    let mut shown: Vec<String> = all
        .split_off(matching.saturating_sub(want))
        .iter()
        .map(|line| cut(line, LINE_CHARS))
        .collect();
    let mut bytes: usize = shown.iter().map(|l| l.len() + 1).sum();
    while bytes > TEXT_CAP_BYTES && shown.len() > 1 {
        bytes -= shown.remove(0).len() + 1;
    }
    let mut text = format!("{TERMINAL} #{} · {} lines", terminal.0, thousands(total));
    if let Some(needle) = grep {
        text.push_str(&format!(
            " · {} matching \"{}\"",
            thousands(matching),
            cut(needle, 80)
        ));
    }
    if !shown.is_empty() {
        let sep = if grep.is_some() { "," } else { " ·" };
        text.push_str(&format!("{sep} last {}", shown.len()));
    }
    for line in &shown {
        text.push('\n');
        text.push_str(line);
    }
    let earlier = matching - shown.len();
    let more = (earlier > 0 && want < 400).then(|| {
        let mut next = json!({"terminal": terminal.0, "lines": 400});
        if let (Some(g), Some(map)) = (grep, next.as_object_mut()) {
            map.insert("grep".to_owned(), json!(g));
        }
        format!("forge_read(\"{TERMINAL_OUTPUT}\", {next})")
    });
    if let Some(more) = &more {
        text.push_str(&format!("\n… {earlier} earlier: {more}"));
    }
    let data = json!({
        "terminal": terminal.0,
        "total_lines": total,
        "matching": matching,
        "lines": shown,
    });
    if ReadFormat::of(params) == ReadFormat::Json {
        text = data.to_string();
    }
    Ok(ReadOutcome {
        text,
        data,
        rev: ctx.rev,
        more,
    })
}

fn render_run(reply: Reply, input: &Value, _ctx: &RenderCtx) -> Result<ActOutcome, SurfaceError> {
    let Reply::Term {
        reply: TermReply::Opened { terminal },
    } = reply
    else {
        return Err(unexpected_reply(TERMINAL_RUN));
    };
    let id = terminal.id.0;
    let command = echo(input, "command", ECHO_CHARS).unwrap_or_default();
    let place = echo(input, "cwd", ECHO_CHARS)
        .filter(|cwd| !cwd.is_empty())
        .unwrap_or_else(|| "the project folder".to_owned());
    Ok(ActOutcome {
        text: format!(
            "terminal #{id} running \"{command}\" in {place}, where the user can see it\nwhen it ends: forge_wait([\"{TERMINAL_EXITED}\"], 55) then forge_read(\"{TERMINAL_OUTPUT}\", {{\"terminal\": {id}, \"grep\": \"error\"}})"
        ),
        data: json!({"terminal": id, "kind": kind_name(terminal.kind)}),
        undo: None,
    })
}

fn render_open(reply: Reply, _input: &Value, _ctx: &RenderCtx) -> Result<ActOutcome, SurfaceError> {
    let Reply::Term {
        reply: TermReply::Opened { terminal },
    } = reply
    else {
        return Err(unexpected_reply(TERMINAL_OPEN));
    };
    let id = terminal.id.0;
    Ok(ActOutcome {
        text: format!(
            "terminal #{id} shell opened\ntype: forge_do(\"{TERMINAL_INPUT}\", {{\"terminal\": {id}, \"text\": \"ls\", \"enter\": true}}) then forge_read(\"{TERMINAL_OUTPUT}\", {{\"terminal\": {id}}})"
        ),
        data: json!({"terminal": id, "kind": kind_name(terminal.kind)}),
        undo: None,
    })
}

fn render_input(reply: Reply, input: &Value, _ctx: &RenderCtx) -> Result<ActOutcome, SurfaceError> {
    let Reply::Term {
        reply: TermReply::Written,
    } = reply
    else {
        return Err(unexpected_reply(TERMINAL_INPUT));
    };
    let id = int_param(input, "terminal").unwrap_or_default();
    Ok(ActOutcome {
        text: format!(
            "typed into terminal #{id}; read the result with forge_read(\"{TERMINAL_OUTPUT}\", {{\"terminal\": {id}}})"
        ),
        data: json!({"written": true}),
        undo: None,
    })
}

fn render_close(reply: Reply, input: &Value, _ctx: &RenderCtx) -> Result<ActOutcome, SurfaceError> {
    let Reply::Term {
        reply: TermReply::Closed,
    } = reply
    else {
        return Err(unexpected_reply(TERMINAL_CLOSE));
    };
    let id = int_param(input, "terminal").unwrap_or_default();
    Ok(ActOutcome {
        text: format!("closed terminal #{id} and stopped its processes"),
        data: json!({"closed": true}),
        undo: None,
    })
}

fn render_exited(event: &Event) -> Option<String> {
    let id = event.payload.get("terminal")?.as_u64()?;
    let exit = event.payload.get("exit")?;
    let how = match (
        exit.get("code").and_then(Value::as_u64),
        exit.get("signal").and_then(Value::as_str),
    ) {
        (Some(code), _) => format!("code {code}"),
        (None, Some(signal)) => format!("signal {}", cut(signal, 20)),
        (None, None) => "no code".to_owned(),
    };
    Some(format!("terminal #{id} exited · {how}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::EventSeq;
    use crate::Topic;
    use crate::ipc_term::TermExit;

    fn ctx() -> RenderCtx {
        RenderCtx {
            now_ms: 0,
            rev: 9900,
            only_project: Some(ProjectId(3)),
            caller: Some(SessionId(41)),
        }
    }

    fn bind_ctx(caller: Option<SessionId>) -> BindCtx {
        BindCtx {
            project: ProjectId(3),
            root: PathBuf::from("proj"),
            caller,
            session: None,
        }
    }

    fn info(id: u64, kind: TermKind, opener: Option<i64>, exit: Option<TermExit>) -> TermInfo {
        TermInfo {
            id: TermId(id),
            project: ProjectId(3),
            kind,
            cwd: PathBuf::from("proj"),
            shell: PathBuf::from("pwsh.exe"),
            size: TERM_SIZE,
            running: exit.is_none(),
            exit,
            opened_by: opener.map(SessionId),
        }
    }

    fn snapshot(text: &str) -> Reply {
        Reply::Term {
            reply: TermReply::Snapshot {
                terminal: TermId(7),
                next_seq: 0,
                data: TermBytes::new(text.as_bytes().to_vec()),
            },
        }
    }

    fn shown<T>(out: Result<T, SurfaceError>, pick: fn(T) -> String) -> String {
        out.map(pick).unwrap_or_else(|e| e.to_text())
    }

    #[test]
    fn output_tail_and_grep() {
        let mut raw = String::new();
        for n in 1..=1200 {
            raw.push_str(&format!("\x1b[32mline {n}\x1b[0m ok\r\n"));
        }
        raw.push_str("\x1b[31merror[E0308]\x1b[0m: mismatched types\r\n");
        raw.push_str("Compiling x\rERROR: could not compile `forge-ui`\r\n");
        raw.push_str("error: test failed\r\n\r\n");
        let render = |data: &str, params: Value| {
            shown(
                (RESOURCES[2].render)(snapshot(data), &params, &ctx()),
                |o| o.text,
            )
        };
        insta::assert_snapshot!(
            [
                render(&raw, json!({"terminal": 7, "lines": 3})),
                render(&raw, json!({"terminal": 7, "lines": 2, "grep": "Error"})),
                render(&raw, json!({"terminal": 7, "grep": "no such text"})),
                render(
                    &raw,
                    json!({"terminal": 7, "lines": 400, "grep": "line 1199"})
                ),
                render("", json!({"terminal": 7})),
            ]
            .join("\n---\n")
        );
    }

    #[test]
    fn output_text_stays_under_the_cap_and_json_carries_the_lines() {
        let raw = format!("{}\n", "y".repeat(5_000)).repeat(100);
        let out = (RESOURCES[2].render)(snapshot(&raw), &json!({"lines": 400}), &ctx());
        let Ok(out) = out else {
            panic!("render failed");
        };
        assert!(out.text.len() <= TEXT_CAP_BYTES + 400, "{}", out.text.len());
        assert!(out.more.is_none());
        let json = (RESOURCES[2].render)(
            snapshot("a\nb\n"),
            &json!({"format": "json", "lines": 1}),
            &ctx(),
        )
        .map(|o| o.text);
        assert_eq!(
            json,
            Ok(r#"{"lines":["b"],"matching":2,"terminal":7,"total_lines":2}"#.to_owned())
        );
    }

    #[test]
    fn terminals_render_people_and_agents_openers() {
        let listed = Reply::Term {
            reply: TermReply::Listed {
                terminals: vec![
                    info(9, TermKind::DevServer, Some(7), None),
                    info(
                        7,
                        TermKind::Task,
                        Some(41),
                        Some(TermExit {
                            code: Some(101),
                            signal: None,
                        }),
                    ),
                    info(3, TermKind::Shell, None, None),
                ],
            },
        };
        let empty = Reply::Term {
            reply: TermReply::Listed {
                terminals: Vec::new(),
            },
        };
        let one = Reply::Term {
            reply: TermReply::State {
                terminal: info(3, TermKind::Shell, None, None),
            },
        };
        insta::assert_snapshot!(
            [
                shown((RESOURCES[0].render)(listed, &json!({}), &ctx()), |o| o
                    .text),
                shown((RESOURCES[0].render)(empty, &json!({}), &ctx()), |o| o.text),
                shown((RESOURCES[1].render)(one, &json!({}), &ctx()), |o| o.text),
            ]
            .join("\n---\n")
        );
    }

    #[test]
    fn run_and_open_bind_with_opener_size_kind_and_project_cwd() {
        let ctx = bind_ctx(Some(SessionId(41)));
        let run = (ACTIONS[0].bind)(
            &json!({"command": "  cargo test  ", "cwd": "crates/app"}),
            &ctx,
        );
        let Ok(Request::Term {
            request: TermRequest::Open { spec },
        }) = run
        else {
            panic!("{run:?}");
        };
        assert_eq!(spec.cwd, PathBuf::from("proj").join("crates").join("app"));
        assert_eq!(spec.command.as_deref(), Some("cargo test"));
        assert_eq!(spec.kind, TermKind::Task);
        assert_eq!((spec.size.cols, spec.size.rows), (120, 40));
        assert_eq!(spec.opened_by, Some(SessionId(41)));
        assert_eq!(spec.project, ProjectId(3));

        let open = (ACTIONS[1].bind)(&json!({"cwd": "./"}), &bind_ctx(None));
        let Ok(Request::Term {
            request: TermRequest::Open { spec },
        }) = open
        else {
            panic!("{open:?}");
        };
        assert_eq!(spec.cwd, PathBuf::from("proj"));
        assert_eq!(spec.kind, TermKind::Shell);
        assert_eq!(spec.command, None);
        assert_eq!(spec.opened_by, None);
    }

    #[test]
    fn cwd_must_stay_inside_the_project() {
        let ctx = bind_ctx(Some(SessionId(41)));
        let mut refused = vec!["..", "../x", "a/../../x", "/etc", "\\x"];
        if cfg!(windows) {
            refused.extend(["C:\\Windows", "C:x", "\\\\host\\share"]);
        }
        for cwd in refused {
            let out = (ACTIONS[0].bind)(&json!({"command": "ls", "cwd": cwd}), &ctx);
            assert_eq!(
                out.map_err(|e| e.code),
                Err(SurfaceErrorCode::NotAllowed),
                "{cwd}"
            );
        }
        let empty = (ACTIONS[0].bind)(&json!({"command": "   "}), &ctx);
        assert_eq!(empty.map_err(|e| e.code), Err(SurfaceErrorCode::BadInput));
    }

    #[test]
    fn input_binds_text_with_enter_and_refuses_nothing_to_type() {
        let ctx = bind_ctx(Some(SessionId(41)));
        assert_eq!(
            (ACTIONS[2].bind)(&json!({"terminal": 7, "text": "ls", "enter": true}), &ctx),
            Ok(Request::Term {
                request: TermRequest::Input {
                    terminal: TermId(7),
                    data: TermBytes::new(b"ls\r".to_vec()),
                }
            })
        );
        assert_eq!(
            (ACTIONS[2].bind)(&json!({"terminal": 7, "text": ""}), &ctx).map_err(|e| e.code),
            Err(SurfaceErrorCode::BadInput)
        );
        assert_eq!(
            (ACTIONS[3].bind)(&json!({"terminal": 7}), &ctx),
            Ok(Request::Term {
                request: TermRequest::Close {
                    terminal: TermId(7)
                }
            })
        );
        assert_eq!(
            (RESOURCES[0].bind)(&json!({"project": 5}), &ctx),
            Ok(Request::Term {
                request: TermRequest::List {
                    project: ProjectId(5)
                }
            })
        );
    }

    #[test]
    fn exit_event_renders_code_or_signal() {
        let event = |payload: Value| Event {
            seq: EventSeq(1),
            at_ms: 0,
            topic: Topic::project(ProjectId(3)),
            kind: "term.exited".into(),
            payload,
        };
        assert_eq!(
            render_exited(&event(
                json!({"terminal": 7, "exit": {"code": 101, "signal": null}})
            ))
            .as_deref(),
            Some("terminal #7 exited · code 101")
        );
        assert_eq!(
            render_exited(&event(
                json!({"terminal": 7, "exit": {"code": null, "signal": "KILL"}})
            ))
            .as_deref(),
            Some("terminal #7 exited · signal KILL")
        );
        assert_eq!(render_exited(&event(json!({}))), None);
    }

    #[test]
    fn renders_reject_other_replies() {
        assert_eq!(
            (ACTIONS[0].render)(Reply::Pong, &json!({}), &ctx()).map_err(|e| e.code),
            Err(SurfaceErrorCode::Internal)
        );
        assert_eq!(
            (RESOURCES[2].render)(Reply::Pong, &json!({}), &ctx()).map_err(|e| e.code),
            Err(SurfaceErrorCode::Internal)
        );
    }

    #[test]
    fn action_replies_echo_the_command_and_terminal_cut_and_one_lined() {
        let opened = || Reply::Term {
            reply: TermReply::Opened {
                terminal: info(7, TermKind::Task, Some(42), None),
            },
        };
        let text = |id: usize, reply: Reply, input: Value| {
            (ACTIONS[id].render)(reply, &input, &ctx()).map_or_else(|e| e.to_text(), |o| o.text)
        };
        let run = text(0, opened(), json!({"command": "cargo test -p forge-ui"}));
        assert_eq!(
            run.lines().next(),
            Some(
                "terminal #7 running \"cargo test -p forge-ui\" in the project folder, where the user can see it"
            )
        );
        let long = format!("cargo test {}\nrm -rf target", "x".repeat(300));
        let run = text(
            0,
            opened(),
            json!({"command": long, "cwd": "crates/forge-ui"}),
        );
        let first = run.lines().next().unwrap_or_default();
        assert!(first.contains("x…\" in crates/forge-ui"), "{first}");
        assert!(!run.contains("rm -rf"), "{run}");
        assert!(first.chars().count() < 160, "{first}");
        let typed = text(
            2,
            Reply::Term {
                reply: TermReply::Written,
            },
            json!({"terminal": 7, "text": "ls"}),
        );
        assert!(typed.starts_with("typed into terminal #7;"), "{typed}");
        assert!(typed.contains(r#"{"terminal": 7}"#), "{typed}");
        let closed = text(
            3,
            Reply::Term {
                reply: TermReply::Closed,
            },
            json!({"terminal": 7}),
        );
        assert_eq!(closed, "closed terminal #7 and stopped its processes");
    }
}
