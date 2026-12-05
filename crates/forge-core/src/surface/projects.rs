use serde_json::{Value, json};

use super::catalogue::{ReadFormat, cut, unexpected_reply};
use super::error::SurfaceError;
use super::exposure::Exposure;
use super::schema::Schema;
use super::spec::{ActionSpec, BindCtx, EventSpec, ReadOutcome, RenderCtx, ResourceSpec, Scope};
use crate::Project;
use crate::ipc::{Reply, Request};

pub const FEATURE: &str = "projects";
pub const PROJECTS: &str = "projects";
pub const PROJECT_OPEN: &str = "project.open";
pub const GRANT_NOTE: &str = "others need the workspace grant; ask the user";

pub const EXPOSE_LIST: Exposure = Exposure::Resource(PROJECTS);
pub const EXPOSE_OPEN: Exposure = Exposure::LaterAction(PROJECT_OPEN);

pub const LATER: &[&str] = &[PROJECT_OPEN];

pub static ACTIONS: [ActionSpec; 0] = [];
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
}
