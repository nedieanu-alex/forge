use std::path::{Component, Path};

use serde_json::{Value, json};

use super::catalogue::{cut, int_param, unexpected_reply};
use super::error::{SurfaceError, SurfaceErrorCode};
use super::exposure::Exposure;
use super::schema::{Prop, Schema, Ty};
use super::spec::{
    ActOutcome, ActionSpec, BindCtx, Class, EventSpec, RenderCtx, ResourceSpec, Scope, Undo,
};
use crate::ipc::{Reply, Request};
use crate::ipc_editor::{EditorCall, EditorReply};

pub const FEATURE: &str = "editor";
pub const EDITOR_OPEN: &str = "editor.open";
pub const EVENT_KIND: &str = "editor.open";
pub const MAX_PATH_CHARS: u32 = 1024;
pub const MAX_LINE: i64 = 10_000_000;
const PATH_ECHO_CHARS: usize = 120;

pub const EXPOSE_OPEN: Exposure = Exposure::Action(EDITOR_OPEN);

pub const LATER: &[&str] = &[];

pub static RESOURCES: [ResourceSpec; 0] = [];
pub static EVENTS: [EventSpec; 0] = [];

pub static ACTIONS: [ActionSpec; 1] = [ActionSpec {
    id: EDITOR_OPEN,
    feature: FEATURE,
    help: "show a file at a line in the user's editor",
    class: Class::Write,
    scope: Scope::Project,
    input: Schema {
        props: &[
            Prop {
                name: "path",
                ty: Ty::Str {
                    max_len: MAX_PATH_CHARS,
                },
                required: true,
                help: "file path relative to the project root",
            },
            Prop {
                name: "line",
                ty: Ty::Int {
                    min: 1,
                    max: MAX_LINE,
                },
                required: false,
                help: "line to show, starting at 1",
            },
        ],
    },
    output: "asked",
    example: "{\"path\": \"crates/forge-ui/src/sessions.rs\", \"line\": 507}",
    errors: &[
        SurfaceErrorCode::BadInput,
        SurfaceErrorCode::NotAllowed,
        SurfaceErrorCode::NotFound,
    ],
    undo: Undo::None,
    bind: bind_open,
    render: render_open,
    self_service: false,
    person: None,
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

pub fn project_relative(raw: &str) -> Result<String, SurfaceError> {
    let raw = raw.trim();
    let outside = || {
        refuse(
            SurfaceErrorCode::NotAllowed,
            "path is outside the project".to_owned(),
            Some("give a path relative to the project root, without `..`".to_owned()),
        )
    };
    let empty = || {
        refuse(
            SurfaceErrorCode::BadInput,
            "`editor.open`: path names no file".to_owned(),
            Some("give a file path relative to the project root".to_owned()),
        )
    };
    if raw.is_empty() {
        return Err(empty());
    }
    if raw.starts_with(['/', '\\']) {
        return Err(outside());
    }
    let unified = raw.replace('\\', "/");
    let mut parts: Vec<String> = Vec::new();
    for part in Path::new(&unified).components() {
        match part {
            Component::Normal(name) if name.to_string_lossy().contains(':') => {
                return Err(outside());
            }
            Component::Normal(name) => parts.push(name.to_string_lossy().into_owned()),
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return Err(outside());
            }
        }
    }
    if parts.is_empty() {
        return Err(empty());
    }
    Ok(parts.join("/"))
}

fn bind_open(input: &Value, ctx: &BindCtx) -> Result<Request, SurfaceError> {
    let raw = input.get("path").and_then(Value::as_str).ok_or_else(|| {
        refuse(
            SurfaceErrorCode::BadInput,
            "`editor.open`: missing field `path`".to_owned(),
            Some(format!(
                "example: forge_do(\"editor.open\", {})",
                ACTIONS[0].example
            )),
        )
    })?;
    let path = project_relative(raw)?;
    let line = int_param(input, "line")
        .and_then(|n| u32::try_from(n).ok())
        .filter(|n| *n >= 1);
    Ok(Request::Editor {
        call: EditorCall::Open {
            project: ctx.project,
            path,
            line,
        },
    })
}

fn render_open(reply: Reply, input: &Value, ctx: &RenderCtx) -> Result<ActOutcome, SurfaceError> {
    let Reply::Editor {
        reply: EditorReply::Asked { event },
    } = reply
    else {
        return Err(unexpected_reply(EDITOR_OPEN));
    };
    let mut file = input
        .get("path")
        .and_then(Value::as_str)
        .and_then(|raw| project_relative(raw).ok())
        .map_or_else(|| "the file".to_owned(), |path| cut(&path, PATH_ECHO_CHARS));
    if let Some(line) = int_param(input, "line") {
        file.push_str(&format!(":{line}"));
    }
    let text = match ctx.only_project {
        Some(project) => format!(
            "asked the Forge window to show {file} (it opens when the window shows project {})",
            project.0
        ),
        None => format!(
            "asked the Forge window to show {file} (it opens when the window shows this project)"
        ),
    };
    Ok(ActOutcome {
        text,
        data: json!({"asked": true, "event": event.0}),
        undo: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{EventSeq, ProjectId};

    fn ctx() -> BindCtx {
        BindCtx::project(ProjectId(3))
    }

    #[test]
    fn open_binds_a_normalised_relative_path_and_line() {
        assert_eq!(
            (ACTIONS[0].bind)(&json!({"path": "./crates\\a/./b.rs", "line": 12}), &ctx()),
            Ok(Request::Editor {
                call: EditorCall::Open {
                    project: ProjectId(3),
                    path: "crates/a/b.rs".into(),
                    line: Some(12),
                }
            })
        );
        let no_line = (ACTIONS[0].bind)(&json!({"path": "a.rs"}), &ctx());
        assert!(matches!(
            no_line,
            Ok(Request::Editor {
                call: EditorCall::Open { line: None, .. }
            })
        ));
    }

    #[test]
    fn open_refuses_paths_that_leave_the_project() {
        for raw in ["../a.rs", "a/../../b", "/etc/passwd", "\\x", "C:\\x", ".."] {
            let err = (ACTIONS[0].bind)(&json!({"path": raw}), &ctx()).unwrap_err();
            assert_eq!(err.code, SurfaceErrorCode::NotAllowed, "{raw}");
        }
        for raw in ["", "  ", "./"] {
            let err = (ACTIONS[0].bind)(&json!({"path": raw}), &ctx()).unwrap_err();
            assert_eq!(err.code, SurfaceErrorCode::BadInput, "{raw:?}");
        }
    }

    fn asked(input: Value) -> ActOutcome {
        render_open(
            Reply::Editor {
                reply: EditorReply::Asked { event: EventSeq(7) },
            },
            &input,
            &RenderCtx {
                now_ms: 0,
                rev: 0,
                only_project: Some(ProjectId(3)),
                caller: None,
            },
        )
        .unwrap()
    }

    #[test]
    fn open_renders_what_was_asked() {
        let out = asked(json!({"path": "crates/forge-ui/src/sessions.rs", "line": 507}));
        assert_eq!(
            out.text,
            "asked the Forge window to show crates/forge-ui/src/sessions.rs:507 (it opens when the window shows project 3)"
        );
        assert_eq!(out.data, json!({"asked": true, "event": 7}));
    }

    #[test]
    fn open_echo_of_a_long_multi_line_path_is_cut_and_one_lined() {
        let long = format!("src/{}\nnext.rs", "a".repeat(400));
        let out = asked(json!({"path": long}));
        assert!(!out.text.contains('\n'), "{}", out.text);
        assert!(out.text.contains("a… (it opens"), "{}", out.text);
        assert!(out.text.chars().count() < 240, "{}", out.text);
    }
}
