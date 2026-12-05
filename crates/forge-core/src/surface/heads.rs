use serde_json::{Value, json};

use super::catalogue::{ReadFormat, cut, int_param, unexpected_reply};
use super::error::{SurfaceError, SurfaceErrorCode};
use super::exposure::Exposure;
use super::schema::{Prop, Schema, Ty};
use super::spec::{ActionSpec, BindCtx, EventSpec, ReadOutcome, RenderCtx, ResourceSpec, Scope};
use crate::SessionId;
use crate::hydra::{HeadCall, HeadDiff, HeadId, HeadReply};
use crate::ipc::{Reply, Request};

pub const FEATURE: &str = "heads";
pub const HEAD_DIFF: &str = "head.diff";

pub const EXPOSE_DIFF: Exposure = Exposure::Resource(HEAD_DIFF);

pub const LATER: &[&str] = &[];

pub const TEXT_CAP_BYTES: usize = 3_200;
const FOOTER_BYTES: usize = 160;
const MAX_FILES: usize = 20;
const PATH_CHARS: usize = 100;

pub static ACTIONS: [ActionSpec; 0] = [];
pub static EVENTS: [EventSpec; 0] = [];

pub static RESOURCES: [ResourceSpec; 1] = [ResourceSpec {
    id: HEAD_DIFF,
    feature: FEATURE,
    help: "a Hydra head's diff against its base (your own heads)",
    scope: Scope::Project,
    params: Schema {
        props: &[
            Prop {
                name: "head",
                ty: Ty::Int {
                    min: 1,
                    max: i64::MAX,
                },
                required: true,
                help: "head id from subagent_list",
            },
            Prop {
                name: "lead",
                ty: Ty::Int {
                    min: 1,
                    max: i64::MAX,
                },
                required: false,
                help: "lead session id; agents are always their own lead",
            },
        ],
    },
    fields: &["head", "files", "added", "removed", "truncated"],
    bind: bind_diff,
    render: render_diff,
}];

fn bind_diff(params: &Value, ctx: &BindCtx) -> Result<Request, SurfaceError> {
    let head = int_param(params, "head")
        .map(HeadId)
        .ok_or_else(|| SurfaceError {
            code: SurfaceErrorCode::BadInput,
            message: "`head.diff`: missing field `head`".to_owned(),
            valid: Vec::new(),
            example: Some("forge_read(\"head.diff\", {\"head\": 5})".to_owned()),
            next: Some("list your heads with subagent_list".to_owned()),
        })?;
    let lead = int_param(params, "lead")
        .map(SessionId)
        .or(ctx.caller)
        .ok_or_else(|| SurfaceError {
            code: SurfaceErrorCode::BadInput,
            message: "`head.diff`: a person names the lead session".to_owned(),
            valid: Vec::new(),
            example: Some("forge_read(\"head.diff\", {\"head\": 5, \"lead\": 42})".to_owned()),
            next: None,
        })?;
    Ok(Request::Heads {
        cap: None,
        lead: Some(lead),
        call: HeadCall::Diff { head },
    })
}

fn cut_bytes(text: &str, max: usize) -> &str {
    if text.len() <= max {
        return text;
    }
    let mut end = max;
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    &text[..end]
}

fn render_diff(reply: Reply, params: &Value, ctx: &RenderCtx) -> Result<ReadOutcome, SurfaceError> {
    let Reply::Heads {
        reply: HeadReply::Diff(diff),
    } = reply
    else {
        return Err(unexpected_reply(HEAD_DIFF));
    };
    let added: u32 = diff.files.iter().map(|f| f.added).sum();
    let removed: u32 = diff.files.iter().map(|f| f.removed).sum();
    let mut text = format!(
        "head #{} · {} files · +{added} −{removed} · rev {}",
        diff.head.0,
        diff.files.len(),
        ctx.rev
    );
    for file in diff.files.iter().take(MAX_FILES) {
        text.push_str(&format!(
            "\n{} +{} −{}",
            cut(&file.path, PATH_CHARS),
            file.added,
            file.removed
        ));
    }
    if diff.files.len() > MAX_FILES {
        text.push_str(&format!("\n… {} more files", diff.files.len() - MAX_FILES));
    }
    let room = TEXT_CAP_BYTES.saturating_sub(text.len() + FOOTER_BYTES + 2);
    let shown = cut_bytes(&diff.patch, room);
    if !shown.is_empty() {
        text.push_str("\n\n");
        text.push_str(shown);
    }
    if shown.len() < diff.patch.len() || diff.truncated {
        text.push_str(&format!(
            "\n… patch cut at {} of {} bytes; truncated by Hydra: {}",
            shown.len(),
            diff.patch.len(),
            if diff.truncated { "yes" } else { "no" }
        ));
    }
    let data = head_diff_data(&diff, added, removed);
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

fn head_diff_data(diff: &HeadDiff, added: u32, removed: u32) -> Value {
    json!({
        "head": diff.head.0,
        "added": added,
        "removed": removed,
        "truncated": diff.truncated,
        "files": diff
            .files
            .iter()
            .map(|f| json!({"path": f.path, "added": f.added, "removed": f.removed}))
            .collect::<Vec<_>>(),
        "patch_bytes": diff.patch.len(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ProjectId;
    use crate::hydra::HeadDiffFile;

    fn ctx() -> RenderCtx {
        RenderCtx {
            now_ms: 0,
            rev: 9900,
            only_project: Some(ProjectId(3)),
            caller: Some(SessionId(42)),
        }
    }

    fn diff(patch: String, truncated: bool) -> Reply {
        Reply::Heads {
            reply: HeadReply::Diff(HeadDiff {
                head: HeadId(5),
                patch,
                files: vec![
                    HeadDiffFile {
                        path: "crates/forge-ui/src/sessions.rs".into(),
                        added: 80,
                        removed: 10,
                    },
                    HeadDiffFile {
                        path: "crates/forge-core/src/lib.rs".into(),
                        added: 40,
                        removed: 4,
                    },
                ],
                truncated,
            }),
        }
    }

    #[test]
    fn head_diff_binds_to_the_callers_own_lead() {
        let mut ctx = BindCtx::project(ProjectId(3));
        ctx.caller = Some(SessionId(42));
        assert_eq!(
            (RESOURCES[0].bind)(&json!({"head": 5}), &ctx),
            Ok(Request::Heads {
                cap: None,
                lead: Some(SessionId(42)),
                call: HeadCall::Diff { head: HeadId(5) }
            })
        );
        assert_eq!(
            (RESOURCES[0].bind)(&json!({"head": 5, "lead": 9}), &ctx),
            Ok(Request::Heads {
                cap: None,
                lead: Some(SessionId(9)),
                call: HeadCall::Diff { head: HeadId(5) }
            }),
            "a named lead is passed through so the door can refuse another lead's head"
        );
    }

    #[test]
    fn head_diff_needs_a_lead_from_people() {
        let ctx = BindCtx::project(ProjectId(3));
        let err = (RESOURCES[0].bind)(&json!({"head": 5}), &ctx);
        assert_eq!(err.map_err(|e| e.code), Err(SurfaceErrorCode::BadInput));
        assert_eq!(
            (RESOURCES[0].bind)(&json!({"head": 5, "lead": 9}), &ctx),
            Ok(Request::Heads {
                cap: None,
                lead: Some(SessionId(9)),
                call: HeadCall::Diff { head: HeadId(5) }
            })
        );
    }

    #[test]
    fn head_diff_renders_files_and_a_capped_patch() {
        let render = RESOURCES[0].render;
        let short = render(
            diff("--- a/x\n+++ b/x\n@@ -1 +1 @@\n-a\n+b\n".into(), false),
            &Value::Null,
            &ctx(),
        );
        let long = render(diff("+é".repeat(4_000), true), &Value::Null, &ctx());
        let Ok(long_out) = &long else {
            panic!("render failed");
        };
        assert!(
            long_out.text.len() <= TEXT_CAP_BYTES,
            "{}",
            long_out.text.len()
        );
        let json_page = render(diff("p".into(), false), &json!({"format": "json"}), &ctx());
        let wrong = render(Reply::Pong, &Value::Null, &ctx());
        assert_eq!(wrong.map_err(|e| e.code), Err(SurfaceErrorCode::Internal));
        let mut texts: Vec<String> = [short, json_page]
            .into_iter()
            .map(|r| r.map(|o| o.text).unwrap_or_else(|e| e.to_text()))
            .collect();
        let tail: Vec<&str> = long_out.text.lines().rev().take(1).collect();
        texts.push(tail.join("\n"));
        insta::assert_snapshot!(texts.join("\n---\n"));
    }
}
