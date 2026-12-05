use std::path::PathBuf;

use serde_json::{Value, json};

use super::catalogue::{ReadFormat, cut, unexpected_reply};
use super::error::{SurfaceError, SurfaceErrorCode};
use super::exposure::Exposure;
use super::schema::{Prop, Schema, Ty};
use super::spec::{
    ActOutcome, ActionSpec, BindCtx, Class, EventSpec, ReadOutcome, RenderCtx, ResourceSpec, Scope,
    Undo,
};
use crate::Project;
use crate::ipc::{Reply, Request};

pub const FEATURE: &str = "projects";
pub const PROJECTS: &str = "projects";
pub const PROJECT_OPEN: &str = "project.open";
pub const GRANT_NOTE: &str = "others need the workspace grant; ask the user";

pub const EXPOSE_LIST: Exposure = Exposure::Resource(PROJECTS);
pub const EXPOSE_OPEN: Exposure = Exposure::Action(PROJECT_OPEN);

pub const LATER: &[&str] = &[];

pub static ACTIONS: [ActionSpec; 1] = [ActionSpec {
    id: PROJECT_OPEN,
    feature: FEATURE,
    help: "open or add a project folder (others need the workspace grant)",
    class: Class::Write,
    scope: Scope::App,
    input: Schema {
        props: &[Prop {
            name: "root",
            ty: Ty::Str { max_len: 1024 },
            required: true,
            help: "the project's absolute folder",
        }],
    },
    output: "project id",
    example: r#"{"root": "/work/site"}"#,
    errors: &[
        SurfaceErrorCode::BadInput,
        SurfaceErrorCode::NeedsGrant,
        SurfaceErrorCode::NotAllowed,
    ],
    undo: Undo::None,
    bind: bind_open,
    render: render_open,
    self_service: false,
    person: None,
}];
pub static EVENTS: [EventSpec; 0] = [];

pub static RESOURCES: [ResourceSpec; 1] = [ResourceSpec {
    id: PROJECTS,
    feature: FEATURE,
    help: "projects you can work in, with ids and folders",
    scope: Scope::App,
    params: Schema::EMPTY,
    fields: &["id", "name", "root"],
    bind: bind_projects,
    render: render_projects,
}];

fn bind_projects(_params: &Value, _ctx: &BindCtx) -> Result<Request, SurfaceError> {
    Ok(Request::ListProjects)
}

fn bind_open(input: &Value, _ctx: &BindCtx) -> Result<Request, SurfaceError> {
    let root = PathBuf::from(
        input
            .get("root")
            .and_then(Value::as_str)
            .unwrap_or_default(),
    );
    if !root.is_absolute() {
        return Err(SurfaceError {
            code: SurfaceErrorCode::BadInput,
            message: format!("root must be an absolute folder, not `{}`", root.display()),
            valid: Vec::new(),
            example: Some(format!(
                "forge_do(\"{PROJECT_OPEN}\", {{\"root\": \"<absolute folder>\"}})"
            )),
            next: None,
        });
    }
    Ok(Request::OpenProject { root })
}

fn render_open(reply: Reply, _input: &Value, _ctx: &RenderCtx) -> Result<ActOutcome, SurfaceError> {
    let Reply::Project { project, branch } = reply else {
        return Err(unexpected_reply(PROJECT_OPEN));
    };
    let mut text = format!(
        "opened project #{} \"{}\" at {}",
        project.id.0,
        cut(&project.name, 60),
        project.root.display()
    );
    if let Some(branch) = &branch {
        text.push_str(&format!(" (branch {})", cut(branch, 60)));
    }
    Ok(ActOutcome {
        text,
        data: json!({
            "project": project.id.0,
            "name": project.name,
            "root": project.root,
            "branch": branch,
        }),
        undo: None,
    })
}

fn project_line(project: &Project) -> String {
    format!(
        "#{} \"{}\" {}",
        project.id.0,
        cut(&project.name, 60),
        project.root.display()
    )
}

fn render_projects(
    reply: Reply,
    params: &Value,
    ctx: &RenderCtx,
) -> Result<ReadOutcome, SurfaceError> {
    let Reply::Projects { projects } = reply else {
        return Err(unexpected_reply(PROJECTS));
    };
    let total = projects.len();
    let shown: Vec<&Project> = projects
        .iter()
        .filter(|p| ctx.only_project.is_none_or(|only| p.id == only))
        .collect();
    let mut text = if ctx.only_project.is_some() {
        format!(
            "{PROJECTS} · {} of {total} shown · rev {}",
            shown.len(),
            ctx.rev
        )
    } else {
        format!("{PROJECTS} · {total} total · rev {}", ctx.rev)
    };
    for project in &shown {
        text.push('\n');
        text.push_str(&project_line(project));
    }
    let hidden = total - shown.len();
    if hidden > 0 {
        text.push('\n');
        text.push_str(GRANT_NOTE);
    }
    let data = json!({
        "total": total,
        "hidden": hidden,
        "rows": shown
            .iter()
            .map(|p| json!({"id": p.id.0, "name": p.name, "root": p.root}))
            .collect::<Vec<_>>(),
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

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;
    use crate::ProjectId;

    fn project(id: i64, name: &str) -> Project {
        Project {
            id: ProjectId(id),
            root: PathBuf::from(name.to_lowercase()),
            name: name.into(),
            created_at_ms: 0,
        }
    }

    fn render(only_project: Option<ProjectId>) -> String {
        let reply = Reply::Projects {
            projects: vec![project(5, "Site"), project(3, "Forge"), project(1, "Notes")],
        };
        let ctx = RenderCtx {
            now_ms: 0,
            rev: 9812,
            only_project,
            caller: None,
        };
        (RESOURCES[0].render)(reply, &Value::Null, &ctx)
            .map(|o| o.text)
            .unwrap_or_else(|e| e.to_text())
    }

    #[test]
    fn projects_render_own_project_with_grant_note() {
        insta::assert_snapshot!([render(Some(ProjectId(3))), render(None)].join("\n---\n"));
    }

    #[test]
    fn projects_bind_to_list_projects() {
        let ctx = BindCtx::project(ProjectId(3));
        assert_eq!(
            (RESOURCES[0].bind)(&Value::Null, &ctx),
            Ok(Request::ListProjects)
        );
    }

    #[test]
    fn project_open_binds_absolute_roots_and_renders_the_project() {
        let ctx = BindCtx::project(ProjectId(3));
        let root = std::env::temp_dir().join("site");
        let bound = (ACTIONS[0].bind)(&json!({"root": root.to_string_lossy()}), &ctx);
        assert_eq!(bound, Ok(Request::OpenProject { root: root.clone() }));
        let relative = (ACTIONS[0].bind)(&json!({"root": "site"}), &ctx);
        assert_eq!(
            relative.map_err(|e| e.code),
            Err(SurfaceErrorCode::BadInput)
        );
        let ctx = RenderCtx {
            now_ms: 0,
            rev: 1,
            only_project: None,
            caller: None,
        };
        let out = (ACTIONS[0].render)(
            Reply::Project {
                project: project(4, "Site"),
                branch: Some("main".into()),
            },
            &json!({"root": "site"}),
            &ctx,
        );
        assert_eq!(
            out.map(|o| o.text),
            Ok("opened project #4 \"Site\" at site (branch main)".to_owned())
        );
    }
}
