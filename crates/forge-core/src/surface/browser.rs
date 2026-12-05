use serde_json::{Value, json};

use super::catalogue::{ReadFormat, cut, input_project, int_param, snake, unexpected_reply};
use super::error::{SurfaceError, SurfaceErrorCode};
use super::exposure::Exposure;
use super::schema::{Prop, Schema, Ty};
use super::spec::{
    ActOutcome, ActionSpec, BindCtx, Class, EventSpec, ReadOutcome, RenderCtx, ResourceSpec, Scope,
    Undo,
};
use crate::SessionId;
use crate::browser::{BrowserError, BrowserTabView, Control, TabId, TabOwner};
use crate::ipc::{Reply, Request};
use crate::ipc_browser::{BrowserAdmin, BrowserAdminReply, BrowserRequest, BrowserServiceReply};

pub const FEATURE: &str = "browser";
pub const BROWSER_TABS: &str = "browser.tabs";
pub const BROWSER_TAB_CLOSE: &str = "browser.tab.close";

pub const EXPOSE_TABS: Exposure = Exposure::Resource(BROWSER_TABS);
pub const EXPOSE_TAB_CLOSE: Exposure = Exposure::Action(BROWSER_TAB_CLOSE);

pub const LATER: &[&str] = &[];

const MAX_TABS: usize = 30;
const URL_CHARS: usize = 100;

pub static EVENTS: [EventSpec; 0] = [];

pub static RESOURCES: [ResourceSpec; 1] = [ResourceSpec {
    id: BROWSER_TABS,
    feature: FEATURE,
    help: "browser tabs here: yours, other sessions', the user's",
    scope: Scope::Project,
    params: Schema {
        props: &[Prop {
            name: "project",
            ty: Ty::Int {
                min: i64::MIN,
                max: i64::MAX,
            },
            required: false,
            help: "project id; default this project",
        }],
    },
    fields: &[
        "id", "owner", "session", "url", "title", "control", "device",
    ],
    bind: bind_tabs,
    render: render_tabs,
}];

pub static ACTIONS: [ActionSpec; 1] = [ActionSpec {
    id: BROWSER_TAB_CLOSE,
    feature: FEATURE,
    help: "close your own browser tab",
    class: Class::Write,
    scope: Scope::Project,
    input: Schema {
        props: &[Prop {
            name: "tab",
            ty: Ty::Int {
                min: 0,
                max: i64::MAX,
            },
            required: true,
            help: "tab id from browser.tabs",
        }],
    },
    output: "closed",
    example: "{\"tab\": 4}",
    errors: &[
        SurfaceErrorCode::BadInput,
        SurfaceErrorCode::NotAllowed,
        SurfaceErrorCode::NotFound,
        SurfaceErrorCode::NoWindow,
    ],
    undo: Undo::None,
    bind: bind_tab_close,
    render: render_tab_close,
    self_service: false,
    person: None,
}];

fn bind_tabs(params: &Value, ctx: &BindCtx) -> Result<Request, SurfaceError> {
    Ok(Request::Browser {
        cap: None,
        request: BrowserRequest::View {
            project: input_project(params).unwrap_or(ctx.project),
        },
    })
}

fn bind_tab_close(input: &Value, _ctx: &BindCtx) -> Result<Request, SurfaceError> {
    let tab = int_param(input, "tab")
        .and_then(|n| u64::try_from(n).ok())
        .map(TabId)
        .ok_or_else(|| SurfaceError {
            code: SurfaceErrorCode::BadInput,
            message: "`browser.tab.close`: missing field `tab`".to_owned(),
            valid: Vec::new(),
            example: Some("forge_do(\"browser.tab.close\", {\"tab\": 4})".to_owned()),
            next: Some("list tabs with forge_read(\"browser.tabs\")".to_owned()),
        })?;
    Ok(Request::Browser {
        cap: None,
        request: BrowserRequest::Admin(BrowserAdmin::CloseTab { tab }),
    })
}

fn browser_error(err: BrowserError) -> SurfaceError {
    let (code, message, next) = match err {
        BrowserError::Refused(text) => (SurfaceErrorCode::NotAllowed, text, None),
        BrowserError::Paused => (
            SurfaceErrorCode::Busy,
            "browser control is paused or owned by the user".to_owned(),
            Some("wait, or ask the user to hand it back".to_owned()),
        ),
        BrowserError::Stopped => (
            SurfaceErrorCode::NotAllowed,
            "browser use was stopped by the user".to_owned(),
            Some("do not retry; ask the user".to_owned()),
        ),
        BrowserError::Backend(text) => (SurfaceErrorCode::Unavailable, cut(&text, 200), None),
        BrowserError::NoWindow => (
            SurfaceErrorCode::NoWindow,
            "no Forge window is open to host browser tabs".to_owned(),
            Some("ask the user to open Forge".to_owned()),
        ),
    };
    SurfaceError {
        code,
        message,
        valid: Vec::new(),
        example: None,
        next,
    }
}

fn owner_rank(owner: TabOwner, me: Option<SessionId>) -> u8 {
    match owner {
        TabOwner::Agent { session } if Some(session) == me => 0,
        TabOwner::User => 1,
        TabOwner::Agent { .. } => 2,
    }
}

fn owner_text(owner: TabOwner, me: Option<SessionId>) -> String {
    match owner {
        TabOwner::Agent { session } if Some(session) == me => "yours".to_owned(),
        TabOwner::User => "the user's".to_owned(),
        TabOwner::Agent { session } => format!("session #{}", session.0),
    }
}

fn control_text(control: Control) -> &'static str {
    match control {
        Control::Agent => "agent control",
        Control::Paused => "paused",
        Control::User => "user control",
        Control::Stopped => "stopped",
    }
}

fn tab_line(tab: &BrowserTabView, me: Option<SessionId>) -> String {
    let mut line = format!(
        "tab {} · {} · {}",
        tab.id.0,
        owner_text(tab.owner, me),
        control_text(tab.control)
    );
    if !tab.url.is_empty() {
        line.push_str(" · ");
        line.push_str(&cut(&tab.url, URL_CHARS));
    }
    line
}

fn tab_data(tab: &BrowserTabView, me: Option<SessionId>) -> Value {
    let (owner, session) = match tab.owner {
        TabOwner::User => ("user", None),
        TabOwner::Agent { session } if Some(session) == me => ("you", Some(session.0)),
        TabOwner::Agent { session } => ("session", Some(session.0)),
    };
    json!({
        "id": tab.id.0,
        "owner": owner,
        "session": session,
        "url": tab.url,
        "title": tab.title,
        "control": snake(&tab.control),
        "device": snake(&tab.device),
    })
}

fn render_tabs(reply: Reply, params: &Value, ctx: &RenderCtx) -> Result<ReadOutcome, SurfaceError> {
    let Reply::Browser { reply } = reply else {
        return Err(unexpected_reply(BROWSER_TABS));
    };
    let view = match reply.result.map_err(browser_error)? {
        BrowserServiceReply::View { view } => view,
        BrowserServiceReply::Admin { .. }
        | BrowserServiceReply::Call { .. }
        | BrowserServiceReply::Control { .. }
        | BrowserServiceReply::Tab { .. }
        | BrowserServiceReply::Subscribed { .. }
        | BrowserServiceReply::Still { .. }
        | BrowserServiceReply::Ok => return Err(unexpected_reply(BROWSER_TABS)),
    };
    let me = ctx.caller;
    let project = input_project(params).or(ctx.only_project);
    let mut tabs: Vec<&BrowserTabView> = view.tabs.iter().collect();
    tabs.sort_by_key(|tab| (owner_rank(tab.owner, me), tab.id));
    let mut text = match project {
        Some(project) => format!("{BROWSER_TABS} · project {} · rev {}", project.0, ctx.rev),
        None => format!("{BROWSER_TABS} · rev {}", ctx.rev),
    };
    for tab in tabs.iter().take(MAX_TABS) {
        text.push('\n');
        text.push_str(&tab_line(tab, me));
    }
    if tabs.len() > MAX_TABS {
        text.push_str(&format!("\n… {} more tabs", tabs.len() - MAX_TABS));
    }
    if tabs.is_empty() {
        text.push_str("\nno tabs open; browser_navigate opens yours");
    }
    let data = json!({
        "project": project.map(|p| p.0),
        "total": tabs.len(),
        "rows": tabs.iter().take(MAX_TABS).map(|tab| tab_data(tab, me)).collect::<Vec<_>>(),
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

fn render_tab_close(
    reply: Reply,
    input: &Value,
    _ctx: &RenderCtx,
) -> Result<ActOutcome, SurfaceError> {
    let Reply::Browser { reply } = reply else {
        return Err(unexpected_reply(BROWSER_TAB_CLOSE));
    };
    match reply.result.map_err(browser_error)? {
        BrowserServiceReply::Admin {
            reply: BrowserAdminReply::Ok,
        } => Ok(ActOutcome {
            text: input.get("tab").and_then(Value::as_i64).map_or_else(
                || "closed your browser tab".to_owned(),
                |tab| format!("closed your browser tab {tab}"),
            ),
            data: json!({"closed": true}),
            undo: None,
        }),
        BrowserServiceReply::View { .. }
        | BrowserServiceReply::Call { .. }
        | BrowserServiceReply::Control { .. }
        | BrowserServiceReply::Tab { .. }
        | BrowserServiceReply::Subscribed { .. }
        | BrowserServiceReply::Still { .. }
        | BrowserServiceReply::Ok => Err(unexpected_reply(BROWSER_TAB_CLOSE)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ProjectId;
    use crate::browser::{BrowserPhase, BrowserView, DevicePreset};
    use crate::ipc_browser::BrowserResponse;

    fn ctx(caller: Option<SessionId>) -> RenderCtx {
        RenderCtx {
            now_ms: 0,
            rev: 9900,
            only_project: Some(ProjectId(3)),
            caller,
        }
    }

    fn tab(id: u64, owner: TabOwner, url: &str, control: Control) -> BrowserTabView {
        BrowserTabView {
            id: TabId(id),
            owner,
            url: url.into(),
            title: format!("Title {id}"),
            control,
            device: DevicePreset::Desktop,
        }
    }

    fn view(tabs: Vec<BrowserTabView>) -> Reply {
        Reply::Browser {
            reply: BrowserResponse {
                result: Ok(BrowserServiceReply::View {
                    view: BrowserView {
                        phase: BrowserPhase::Ready,
                        tabs,
                        steps: Vec::new(),
                    },
                }),
            },
        }
    }

    fn failed(err: BrowserError) -> Reply {
        Reply::Browser {
            reply: BrowserResponse { result: Err(err) },
        }
    }

    #[test]
    fn browser_binds_to_view_and_close_tab() {
        let ctx = BindCtx::project(ProjectId(3));
        assert_eq!(
            (RESOURCES[0].bind)(&json!({}), &ctx),
            Ok(Request::Browser {
                cap: None,
                request: BrowserRequest::View {
                    project: ProjectId(3)
                }
            })
        );
        assert_eq!(
            (ACTIONS[0].bind)(&json!({"tab": 4}), &ctx),
            Ok(Request::Browser {
                cap: None,
                request: BrowserRequest::Admin(BrowserAdmin::CloseTab { tab: TabId(4) })
            })
        );
        let missing = (ACTIONS[0].bind)(&json!({}), &ctx);
        assert_eq!(missing.map_err(|e| e.code), Err(SurfaceErrorCode::BadInput));
    }

    #[test]
    fn browser_tabs_render_owner_from_the_callers_view() {
        let mine = SessionId(7);
        let tabs = vec![
            tab(2, TabOwner::User, "https://docs.rs/egui", Control::User),
            tab(
                6,
                TabOwner::Agent {
                    session: SessionId(41),
                },
                "",
                Control::Stopped,
            ),
            tab(
                4,
                TabOwner::Agent { session: mine },
                "https://localhost:5173/settings",
                Control::Agent,
            ),
        ];
        let render = RESOURCES[0].render;
        let agent = render(view(tabs.clone()), &Value::Null, &ctx(Some(mine)));
        let person = render(view(tabs.clone()), &Value::Null, &ctx(None));
        let empty = render(view(Vec::new()), &Value::Null, &ctx(Some(mine)));
        let json_page = render(view(tabs), &json!({"format": "json"}), &ctx(Some(mine)));
        let texts: Vec<String> = [agent, person, empty, json_page]
            .into_iter()
            .map(|r| r.map(|o| o.text).unwrap_or_else(|e| e.to_text()))
            .collect();
        assert!(texts[0].lines().nth(1).is_some_and(|l| l.contains("yours")));
        insta::assert_snapshot!(texts.join("\n---\n"));
    }

    #[test]
    fn browser_close_renders_and_maps_errors() {
        let render = ACTIONS[0].render;
        let closed = render(
            Reply::Browser {
                reply: BrowserResponse {
                    result: Ok(BrowserServiceReply::Admin {
                        reply: BrowserAdminReply::Ok,
                    }),
                },
            },
            &json!({"tab": 4}),
            &ctx(None),
        );
        let input = json!({"tab": 4});
        let no_window = render(failed(BrowserError::NoWindow), &input, &ctx(None));
        let stopped = render(failed(BrowserError::Stopped), &input, &ctx(None));
        let wrong = render(Reply::Pong, &input, &ctx(None));
        assert_eq!(wrong.map_err(|e| e.code), Err(SurfaceErrorCode::Internal));
        let lines: Vec<String> = [closed, no_window, stopped]
            .into_iter()
            .map(|r| r.map(|o| o.text).unwrap_or_else(|e| e.to_text()))
            .collect();
        insta::assert_snapshot!(lines.join("\n---\n"));
    }
}
