use serde_json::{Value, json};

use super::catalogue::{ReadFormat, cut, input_project, unexpected_reply};
use super::error::{SurfaceError, SurfaceErrorCode};
use super::exposure::Exposure;
use super::schema::{Prop, Schema, Ty};
use super::sessions::PROJECT;
use super::spec::{
    ActOutcome, ActionSpec, BindCtx, Class, EventSpec, ReadOutcome, RenderCtx, ResourceSpec, Scope,
    Undo,
};
use crate::ProjectId;
use crate::ipc::{Reply, Request};
use crate::ipc_repo::{
    ChangeOutcome, DiffSide, HunkRef, RepoError, RepoOutcome, RepoRequest, StageOp, StatusState,
};

pub const FEATURE: &str = "repo";
pub const REPO_STATUS: &str = "repo.status";
pub const REPO_DIFF: &str = "repo.diff";
pub const REPO_BRANCHES: &str = "repo.branches";
pub const REPO_STAGE: &str = "repo.stage";
pub const REPO_UNSTAGE: &str = "repo.unstage";
pub const REPO_DISCARD: &str = "repo.discard";
pub const REPO_COMMIT: &str = "repo.commit";
pub const REPO_BRANCH_CREATE: &str = "repo.branch.create";
pub const REPO_BRANCH_SWITCH: &str = "repo.branch.switch";

pub const EXPOSE_STATUS: Exposure = Exposure::Resource(REPO_STATUS);
pub const EXPOSE_DIFF: Exposure = Exposure::Resource(REPO_DIFF);
pub const EXPOSE_BRANCHES: Exposure = Exposure::Resource(REPO_BRANCHES);
pub const EXPOSE_STAGE: Exposure = Exposure::Action(REPO_STAGE);
pub const EXPOSE_UNSTAGE: Exposure = Exposure::Action(REPO_UNSTAGE);
pub const EXPOSE_DISCARD: Exposure = Exposure::Action(REPO_DISCARD);
pub const EXPOSE_COMMIT: Exposure = Exposure::Action(REPO_COMMIT);
pub const EXPOSE_BRANCH_CREATE: Exposure = Exposure::Action(REPO_BRANCH_CREATE);
pub const EXPOSE_BRANCH_SWITCH: Exposure = Exposure::Action(REPO_BRANCH_SWITCH);

pub const LATER: &[&str] = &[];

const CAP: usize = super::sessions::TEXT_CAP_BYTES;
const LINE_CHARS: usize = 160;
const MAX_LISTED_HUNK_IDS: usize = 12;
const PATH_ECHO_CHARS: usize = 120;
const SUBJECT_ECHO_CHARS: usize = 60;

const PATH: Prop = Prop {
    name: "path",
    ty: Ty::Str { max_len: 1024 },
    required: true,
    help: "project-relative path with / separators",
};

const HUNK: Prop = Prop {
    name: "hunk",
    ty: Ty::Str { max_len: 16 },
    required: false,
    help: "hunk id from repo.diff; omit for the whole file",
};

const STAGED: Prop = Prop {
    name: "staged",
    ty: Ty::Bool,
    required: false,
    help: "read the staged side instead of the unstaged one",
};

const MESSAGE: Prop = Prop {
    name: "message",
    ty: Ty::Str { max_len: 4000 },
    required: true,
    help: "commit message",
};

const NAME: Prop = Prop {
    name: "name",
    ty: Ty::Str { max_len: 200 },
    required: true,
    help: "branch name",
};

const WRITE_ERRORS: &[SurfaceErrorCode] = &[
    SurfaceErrorCode::BadInput,
    SurfaceErrorCode::NotAllowed,
    SurfaceErrorCode::NeedsGrant,
    SurfaceErrorCode::NotFound,
    SurfaceErrorCode::Stale,
    SurfaceErrorCode::Busy,
    SurfaceErrorCode::Unavailable,
];

const DISCARD_ERRORS: &[SurfaceErrorCode] = &[
    SurfaceErrorCode::BadInput,
    SurfaceErrorCode::NotAllowed,
    SurfaceErrorCode::NeedsGrant,
    SurfaceErrorCode::NeedsApproval,
    SurfaceErrorCode::NotFound,
    SurfaceErrorCode::Stale,
    SurfaceErrorCode::Busy,
    SurfaceErrorCode::Unavailable,
];

pub static RESOURCES: [ResourceSpec; 3] = [
    ResourceSpec {
        id: REPO_STATUS,
        feature: FEATURE,
        help: "git status of this project, one line per path",
        scope: Scope::Project,
        params: Schema { props: &[PROJECT] },
        fields: &["branch", "head", "ahead", "behind", "rows"],
        bind: bind_status,
        render: render_status,
    },
    ResourceSpec {
        id: REPO_DIFF,
        feature: FEATURE,
        help: "one file's diff by hunk, with the ids repo.stage takes",
        scope: Scope::Project,
        params: Schema {
            props: &[PATH, STAGED, PROJECT],
        },
        fields: &["path", "side", "binary", "hunks"],
        bind: bind_diff,
        render: render_diff,
    },
    ResourceSpec {
        id: REPO_BRANCHES,
        feature: FEATURE,
        help: "local branches and the current one",
        scope: Scope::Project,
        params: Schema { props: &[PROJECT] },
        fields: &["current", "branches"],
        bind: bind_branches,
        render: render_branches,
    },
];

pub static ACTIONS: [ActionSpec; 6] = [
    ActionSpec {
        id: REPO_STAGE,
        feature: FEATURE,
        help: "stage a file or one hunk",
        class: Class::Write,
        scope: Scope::Project,
        input: Schema {
            props: &[PATH, HUNK, PROJECT],
        },
        output: "changed",
        example: r#"{"path": "src/lib.rs", "hunk": "3f2a9c0d41e7b2a8"}"#,
        errors: WRITE_ERRORS,
        undo: Undo::Token,
        bind: bind_stage,
        render: render_stage,
        self_service: false,
        person: None,
    },
    ActionSpec {
        id: REPO_UNSTAGE,
        feature: FEATURE,
        help: "unstage a file or one hunk",
        class: Class::Write,
        scope: Scope::Project,
        input: Schema {
            props: &[PATH, HUNK, PROJECT],
        },
        output: "changed",
        example: r#"{"path": "src/lib.rs"}"#,
        errors: WRITE_ERRORS,
        undo: Undo::Token,
        bind: bind_unstage,
        render: render_unstage,
        self_service: false,
        person: None,
    },
    ActionSpec {
        id: REPO_DISCARD,
        feature: FEATURE,
        help: "throw away unstaged changes to a file or hunk",
        class: Class::Destructive,
        scope: Scope::Project,
        input: Schema {
            props: &[PATH, HUNK, PROJECT],
        },
        output: "changed, safety ref",
        example: r#"{"path": "src/lib.rs"}"#,
        errors: DISCARD_ERRORS,
        undo: Undo::Token,
        bind: bind_discard,
        render: render_discard,
        self_service: false,
        person: Some("Source control, the file's Discard button"),
    },
    ActionSpec {
        id: REPO_COMMIT,
        feature: FEATURE,
        help: "commit what is staged",
        class: Class::Write,
        scope: Scope::Project,
        input: Schema {
            props: &[MESSAGE, PROJECT],
        },
        output: "commit id",
        example: r#"{"message": "Fix the tab strip"}"#,
        errors: WRITE_ERRORS,
        undo: Undo::None,
        bind: bind_commit,
        render: render_commit,
        self_service: false,
        person: None,
    },
    ActionSpec {
        id: REPO_BRANCH_CREATE,
        feature: FEATURE,
        help: "create a branch at HEAD",
        class: Class::Write,
        scope: Scope::Project,
        input: Schema {
            props: &[NAME, PROJECT],
        },
        output: "created",
        example: r#"{"name": "fix/tab-strip"}"#,
        errors: WRITE_ERRORS,
        undo: Undo::None,
        bind: bind_branch_create,
        render: render_branch_create,
        self_service: false,
        person: None,
    },
    ActionSpec {
        id: REPO_BRANCH_SWITCH,
        feature: FEATURE,
        help: "switch branch (refused with uncommitted changes)",
        class: Class::Write,
        scope: Scope::Project,
        input: Schema {
            props: &[NAME, PROJECT],
        },
        output: "switched",
        example: r#"{"name": "main"}"#,
        errors: WRITE_ERRORS,
        undo: Undo::None,
        bind: bind_branch_switch,
        render: render_branch_switch,
        self_service: false,
        person: None,
    },
];

pub static EVENTS: [EventSpec; 0] = [];

#[derive(Clone, Copy)]
enum Op {
    Stage,
    Unstage,
    Discard,
}

fn project_of(input: &Value, ctx: &BindCtx) -> ProjectId {
    input_project(input).unwrap_or(ctx.project)
}

fn bad(message: impl Into<String>, example: &str) -> SurfaceError {
    SurfaceError {
        code: SurfaceErrorCode::BadInput,
        message: message.into(),
        valid: Vec::new(),
        example: Some(example.to_owned()),
        next: None,
    }
}

fn clean_path(input: &Value) -> Result<String, SurfaceError> {
    let example = r#"{"path": "src/lib.rs"}"#;
    let raw = input
        .get("path")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .replace('\\', "/");
    let drive = raw.as_bytes().get(1) == Some(&b':');
    if raw.starts_with('/') || drive || raw.contains('\0') {
        return Err(bad(
            "`path` must be relative to the project folder, like src/lib.rs",
            example,
        ));
    }
    let mut parts = Vec::new();
    for part in raw.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                return Err(bad("`path` must stay inside the project folder", example));
            }
            other if other.eq_ignore_ascii_case(".git") => {
                return Err(bad("`path` may not point into .git", example));
            }
            other => parts.push(other),
        }
    }
    if parts.is_empty() {
        return Err(bad("`path` names no file", example));
    }
    Ok(parts.join("/"))
}

fn hunk_id(input: &Value) -> Result<Option<String>, SurfaceError> {
    let Some(raw) = input.get("hunk").and_then(Value::as_str) else {
        return Ok(None);
    };
    let ok = raw.len() == 16 && raw.bytes().all(|b| b.is_ascii_hexdigit());
    if !ok {
        return Err(bad(
            "`hunk` is the 16-character id repo.diff prints after `hunk`; read repo.diff for it",
            r#"{"path": "src/lib.rs", "hunk": "3f2a9c0d41e7b2a8"}"#,
        ));
    }
    Ok(Some(raw.to_ascii_lowercase()))
}

fn name_param(input: &Value, example: &str) -> Result<String, SurfaceError> {
    let name = input
        .get("name")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .trim();
    let unsafe_name = name.is_empty()
        || name.starts_with('-')
        || name.chars().any(|c| c.is_control() || c.is_whitespace());
    if unsafe_name {
        return Err(bad(
            "`name` must be a branch name without spaces that does not start with `-`",
            example,
        ));
    }
    Ok(name.to_owned())
}

fn bind_status(params: &Value, ctx: &BindCtx) -> Result<Request, SurfaceError> {
    Ok(Request::Repo(RepoRequest::Status {
        project: project_of(params, ctx),
    }))
}

fn bind_diff(params: &Value, ctx: &BindCtx) -> Result<Request, SurfaceError> {
    let side = match params.get("staged").and_then(Value::as_bool) {
        Some(true) => DiffSide::Staged,
        Some(false) | None => DiffSide::Unstaged,
    };
    Ok(Request::Repo(RepoRequest::Diff {
        project: project_of(params, ctx),
        path: clean_path(params)?,
        side,
    }))
}

fn bind_branches(params: &Value, ctx: &BindCtx) -> Result<Request, SurfaceError> {
    Ok(Request::Repo(RepoRequest::Branches {
        project: project_of(params, ctx),
    }))
}

fn stage_request(input: &Value, ctx: &BindCtx, op: Op) -> Result<Request, SurfaceError> {
    let path = clean_path(input)?;
    let hunk = hunk_id(input)?;
    let side = match op {
        Op::Unstage => DiffSide::Staged,
        Op::Stage | Op::Discard => DiffSide::Unstaged,
    };
    let mutation = match (op, hunk) {
        (Op::Stage, None) => StageOp::StageFile { path },
        (Op::Unstage, None) => StageOp::UnstageFile { path },
        (Op::Discard, None) => StageOp::DiscardFile { path },
        (Op::Stage, Some(hash)) => StageOp::StageHunk {
            hunk: HunkRef { path, side, hash },
        },
        (Op::Unstage, Some(hash)) => StageOp::UnstageHunk {
            hunk: HunkRef { path, side, hash },
        },
        (Op::Discard, Some(hash)) => StageOp::DiscardHunk {
            hunk: HunkRef { path, side, hash },
        },
    };
    Ok(Request::Repo(RepoRequest::Stage {
        project: project_of(input, ctx),
        mutation,
    }))
}

fn bind_stage(input: &Value, ctx: &BindCtx) -> Result<Request, SurfaceError> {
    stage_request(input, ctx, Op::Stage)
}

fn bind_unstage(input: &Value, ctx: &BindCtx) -> Result<Request, SurfaceError> {
    stage_request(input, ctx, Op::Unstage)
}

fn bind_discard(input: &Value, ctx: &BindCtx) -> Result<Request, SurfaceError> {
    stage_request(input, ctx, Op::Discard)
}

fn bind_commit(input: &Value, ctx: &BindCtx) -> Result<Request, SurfaceError> {
    let message = input
        .get("message")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .trim();
    if message.is_empty() {
        return Err(bad(
            "`message` is empty; say what the commit does",
            r#"{"message": "Fix the tab strip"}"#,
        ));
    }
    Ok(Request::Repo(RepoRequest::Commit {
        project: project_of(input, ctx),
        message: message.to_owned(),
    }))
}

fn bind_branch_create(input: &Value, ctx: &BindCtx) -> Result<Request, SurfaceError> {
    Ok(Request::Repo(RepoRequest::CreateBranch {
        project: project_of(input, ctx),
        name: name_param(input, r#"{"name": "fix/tab-strip"}"#)?,
    }))
}

fn bind_branch_switch(input: &Value, ctx: &BindCtx) -> Result<Request, SurfaceError> {
    Ok(Request::Repo(RepoRequest::SwitchBranch {
        project: project_of(input, ctx),
        name: name_param(input, r#"{"name": "main"}"#)?,
    }))
}

fn asked_path(input: &Value) -> Option<String> {
    clean_path(input).ok()
}

fn diff_call(path: &str, staged: bool) -> String {
    let side = if staged { r#", "staged": true"# } else { "" };
    format!(
        "forge_read(\"{REPO_DIFF}\", {{\"path\": {}{side}}})",
        json!(path)
    )
}

fn teach(err: RepoError, id: &str, input: &Value) -> SurfaceError {
    let (code, message, next) = match err {
        RepoError::Stale => (
            SurfaceErrorCode::Stale,
            "the diff changed; read repo.diff again".to_owned(),
            Some(asked_path(input).map_or_else(
                || format!("forge_read(\"{REPO_STATUS}\")"),
                |path| diff_call(&path, id == REPO_UNSTAGE),
            )),
        ),
        RepoError::IndexLocked => (
            SurfaceErrorCode::Busy,
            "the git index is locked by another process; try again in a moment".to_owned(),
            None,
        ),
        RepoError::BusyProject => (
            SurfaceErrorCode::Busy,
            "another session is writing in this project".to_owned(),
            Some(r#"forge_wait(["session.turn.ended"], 55)"#.to_owned()),
        ),
        RepoError::NotARepo => (
            SurfaceErrorCode::Unavailable,
            "this project folder is not a git repository".to_owned(),
            Some("run `git init` in your own shell, or ask the user".to_owned()),
        ),
        RepoError::Refused(text) => {
            let next = text.contains("uncommitted").then(|| {
                "commit or discard the changes first; see forge_read(\"repo.status\")".to_owned()
            });
            (SurfaceErrorCode::BadInput, text, next)
        }
    };
    SurfaceError {
        code,
        message,
        valid: Vec::new(),
        example: None,
        next,
    }
}

fn outcome(reply: Reply, id: &str, input: &Value) -> Result<RepoOutcome, SurfaceError> {
    let Reply::Repo(reply) = reply else {
        return Err(unexpected_reply(id));
    };
    reply.result.map_err(|err| teach(err, id, input))
}

fn state_letter(state: StatusState) -> char {
    match state {
        StatusState::Unmodified => '.',
        StatusState::Added => 'A',
        StatusState::Modified => 'M',
        StatusState::Deleted => 'D',
        StatusState::Renamed => 'R',
        StatusState::Copied => 'C',
        StatusState::Untracked => '?',
        StatusState::Conflicted => 'U',
    }
}

fn short_oid(oid: &str) -> String {
    oid.chars().take(7).collect()
}

fn project_label(params: &Value, ctx: &RenderCtx) -> Option<i64> {
    input_project(params).or(ctx.only_project).map(|p| p.0)
}

fn finish(text: String, data: Value, params: &Value, ctx: &RenderCtx) -> ReadOutcome {
    let text = if ReadFormat::of(params) == ReadFormat::Json {
        data.to_string()
    } else {
        text
    };
    ReadOutcome {
        text,
        data,
        rev: ctx.rev,
        more: None,
    }
}

fn render_status(
    reply: Reply,
    params: &Value,
    ctx: &RenderCtx,
) -> Result<ReadOutcome, SurfaceError> {
    let RepoOutcome::Status(status) = outcome(reply, REPO_STATUS, params)? else {
        return Err(unexpected_reply(REPO_STATUS));
    };
    let mut head = REPO_STATUS.to_owned();
    if let Some(project) = project_label(params, ctx) {
        head.push_str(&format!(" · project {project}"));
    }
    head.push_str(&format!(
        " · {}",
        status.branch.as_deref().unwrap_or("detached")
    ));
    if status.ahead > 0 {
        head.push_str(&format!(" ↑{}", status.ahead));
    }
    if status.behind > 0 {
        head.push_str(&format!(" ↓{}", status.behind));
    }
    if let Some(oid) = &status.head {
        head.push_str(&format!(" · head {}", short_oid(oid)));
    }
    head.push_str(&format!(" · rev {}", ctx.rev));
    let mut text = head;
    if status.entries.is_empty() {
        text.push_str("\nclean");
    }
    let mut shown = 0;
    for entry in &status.entries {
        let mut line = format!(
            "{}{} {}",
            state_letter(entry.index),
            state_letter(entry.worktree),
            cut(&entry.path, 300)
        );
        if let Some(from) = &entry.orig_path {
            line.push_str(&format!(" (from {})", cut(from, 300)));
        }
        if text.len() + 1 + line.len() > CAP - 96 {
            break;
        }
        text.push('\n');
        text.push_str(&line);
        shown += 1;
    }
    let left = status.entries.len() - shown;
    if left > 0 {
        text.push_str(&format!(
            "\n… {left} more paths; stage or commit some, or run git status in your shell"
        ));
    }
    let rows: Vec<Value> = status
        .entries
        .iter()
        .map(|e| {
            json!({
                "path": e.path,
                "index": super::catalogue::snake(&e.index),
                "worktree": super::catalogue::snake(&e.worktree),
            })
        })
        .collect();
    let data = json!({
        "project": project_label(params, ctx),
        "branch": status.branch,
        "head": status.head,
        "ahead": status.ahead,
        "behind": status.behind,
        "rows": rows,
    });
    Ok(finish(text, data, params, ctx))
}

fn render_diff(reply: Reply, params: &Value, ctx: &RenderCtx) -> Result<ReadOutcome, SurfaceError> {
    let RepoOutcome::Diff(diff) = outcome(reply, REPO_DIFF, params)? else {
        return Err(unexpected_reply(REPO_DIFF));
    };
    let (side, verb, act) = match diff.side {
        DiffSide::Unstaged => ("unstaged", "stage one", REPO_STAGE),
        DiffSide::Staged => ("staged", "unstage one", REPO_UNSTAGE),
    };
    let n = diff.hunks.len();
    let mut text = format!(
        "{REPO_DIFF} · {} · {side} · {n} hunk{} · rev {}",
        cut(&diff.path, 300),
        if n == 1 { "" } else { "s" },
        ctx.rev
    );
    if diff.binary {
        text.push_str("\nbinary file; no hunks to pick, use repo.stage on the whole path");
    }
    if n == 0 && !diff.binary {
        text.push_str("\nno changes on this side");
    }
    let hint = diff.hunks.first().map(|h| {
        format!(
            "{verb}: forge_do(\"{act}\", {{\"path\": {}, \"hunk\": \"{}\"}})",
            json!(diff.path),
            h.hash
        )
    });
    let reserve = hint.as_ref().map_or(0, String::len) + 320;
    let mut cut_lines = 0;
    let mut shown = 0;
    for hunk in &diff.hunks {
        let head = format!("hunk {} {}", hunk.hash, cut(&hunk.header, 120));
        if text.len() + 1 + head.len() > CAP - reserve {
            break;
        }
        text.push('\n');
        text.push_str(&head);
        shown += 1;
        let mut full = false;
        for line in &hunk.lines {
            let line = cut(line, LINE_CHARS);
            if full || text.len() + 1 + line.len() > CAP - reserve {
                full = true;
                cut_lines += 1;
            } else {
                text.push('\n');
                text.push_str(&line);
            }
        }
    }
    if cut_lines > 0 {
        text.push_str(&format!("\n… {cut_lines} lines cut"));
    }
    if shown < n {
        let ids: Vec<&str> = diff
            .hunks
            .iter()
            .skip(shown)
            .take(MAX_LISTED_HUNK_IDS)
            .map(|h| h.hash.as_str())
            .collect();
        text.push_str(&format!(
            "\n… {} more hunks, ids: {}",
            n - shown,
            ids.join(" ")
        ));
    }
    if let Some(hint) = hint {
        text.push('\n');
        text.push_str(&hint);
    }
    let data = json!({
        "path": diff.path,
        "side": super::catalogue::snake(&diff.side),
        "binary": diff.binary,
        "hunks": diff.hunks.iter().map(|h| json!({
            "hunk": h.hash,
            "header": h.header,
            "lines": h.lines.len(),
        })).collect::<Vec<_>>(),
    });
    Ok(finish(text, data, params, ctx))
}

fn render_branches(
    reply: Reply,
    params: &Value,
    ctx: &RenderCtx,
) -> Result<ReadOutcome, SurfaceError> {
    let RepoOutcome::Branches(list) = outcome(reply, REPO_BRANCHES, params)? else {
        return Err(unexpected_reply(REPO_BRANCHES));
    };
    let mut text = REPO_BRANCHES.to_owned();
    if let Some(project) = project_label(params, ctx) {
        text.push_str(&format!(" · project {project}"));
    }
    text.push_str(&format!(
        " · current {} · {} branch{} · rev {}",
        list.current.as_deref().unwrap_or("(detached)"),
        list.branches.len(),
        if list.branches.len() == 1 { "" } else { "es" },
        ctx.rev
    ));
    let mut shown = 0;
    for name in &list.branches {
        let mark = if list.current.as_deref() == Some(name.as_str()) {
            '*'
        } else {
            ' '
        };
        let line = format!("{mark} {}", cut(name, 200));
        if text.len() + 1 + line.len() > CAP - 64 {
            break;
        }
        text.push('\n');
        text.push_str(&line);
        shown += 1;
    }
    if shown < list.branches.len() {
        text.push_str(&format!(
            "\n… {} more branches",
            list.branches.len() - shown
        ));
    }
    let data = json!({"current": list.current, "branches": list.branches});
    Ok(finish(text, data, params, ctx))
}

fn change(reply: Reply, id: &str, input: &Value) -> Result<ChangeOutcome, SurfaceError> {
    match outcome(reply, id, input)? {
        RepoOutcome::Changed(done) => Ok(done),
        RepoOutcome::Blob { .. }
        | RepoOutcome::Status(_)
        | RepoOutcome::Diff(_)
        | RepoOutcome::Committed { .. }
        | RepoOutcome::Branches(_)
        | RepoOutcome::BranchCreated
        | RepoOutcome::BranchSwitched => Err(unexpected_reply(id)),
    }
}

fn what_changed(input: &Value) -> (String, Option<String>) {
    let path = asked_path(input).unwrap_or_default();
    let shown = cut(&path, PATH_ECHO_CHARS);
    let hunk = hunk_id(input).ok().flatten();
    let what = match &hunk {
        Some(hash) => format!("hunk {} of {shown}", short_hunk(hash)),
        None => shown,
    };
    (what, hunk)
}

fn short_hunk(hash: &str) -> String {
    hash.chars().take(8).collect()
}

fn path_undo(act: &str, input: &Value, staged: bool, hunk: bool) -> String {
    let path = asked_path(input).unwrap_or_default();
    let whole = format!("forge_do(\"{act}\", {{\"path\": {}}})", json!(path));
    if hunk {
        let side = if staged { "staged" } else { "unstaged" };
        format!(
            "{whole} reverts the whole file; for this hunk alone add \"hunk\" with its {side}-side id from {}",
            diff_call(&path, staged)
        )
    } else {
        whole
    }
}

fn render_stage(reply: Reply, input: &Value, _ctx: &RenderCtx) -> Result<ActOutcome, SurfaceError> {
    let done = change(reply, REPO_STAGE, input)?;
    let (what, hunk) = what_changed(input);
    let (text, undo) = if done.changed {
        (
            format!("staged {what}"),
            Some(path_undo(REPO_UNSTAGE, input, true, hunk.is_some())),
        )
    } else {
        (format!("nothing to stage in {what}: already staged"), None)
    };
    Ok(ActOutcome {
        text,
        data: json!({"changed": done.changed}),
        undo,
    })
}

fn render_unstage(
    reply: Reply,
    input: &Value,
    _ctx: &RenderCtx,
) -> Result<ActOutcome, SurfaceError> {
    let done = change(reply, REPO_UNSTAGE, input)?;
    let (what, hunk) = what_changed(input);
    let (text, undo) = if done.changed {
        (
            format!("unstaged {what}"),
            Some(path_undo(REPO_STAGE, input, false, hunk.is_some())),
        )
    } else {
        (
            format!("nothing to unstage in {what}: nothing was staged"),
            None,
        )
    };
    Ok(ActOutcome {
        text,
        data: json!({"changed": done.changed}),
        undo,
    })
}

fn render_discard(
    reply: Reply,
    input: &Value,
    _ctx: &RenderCtx,
) -> Result<ActOutcome, SurfaceError> {
    let done = change(reply, REPO_DISCARD, input)?;
    let (what, _) = what_changed(input);
    let text = match (&done.safety_ref, done.changed) {
        (Some(safety), true) => format!("discarded {what}; safety ref {safety}"),
        (None, true) => format!("discarded {what}"),
        (_, false) => format!("nothing to discard in {what}"),
    };
    let path = asked_path(input).unwrap_or_default();
    let undo = done
        .safety_ref
        .as_ref()
        .filter(|_| done.changed)
        .map(|safety| format!("git restore --source={safety} -- {}", json!(path)));
    Ok(ActOutcome {
        text,
        data: json!({"changed": done.changed, "safety_ref": done.safety_ref}),
        undo,
    })
}

fn render_commit(
    reply: Reply,
    input: &Value,
    _ctx: &RenderCtx,
) -> Result<ActOutcome, SurfaceError> {
    let RepoOutcome::Committed { oid } = outcome(reply, REPO_COMMIT, input)? else {
        return Err(unexpected_reply(REPO_COMMIT));
    };
    let subject = input
        .get("message")
        .and_then(Value::as_str)
        .and_then(|message| message.trim().lines().next())
        .map(|line| cut(line, SUBJECT_ECHO_CHARS))
        .unwrap_or_default();
    Ok(ActOutcome {
        text: format!("committed {} \"{subject}\"", short_oid(&oid)),
        data: json!({"commit": oid}),
        undo: None,
    })
}

fn render_branch_create(
    reply: Reply,
    input: &Value,
    _ctx: &RenderCtx,
) -> Result<ActOutcome, SurfaceError> {
    let RepoOutcome::BranchCreated = outcome(reply, REPO_BRANCH_CREATE, input)? else {
        return Err(unexpected_reply(REPO_BRANCH_CREATE));
    };
    let name = name_param(input, "").unwrap_or_default();
    Ok(ActOutcome {
        text: format!(
            "created branch {} at HEAD; switch to it: forge_do(\"{REPO_BRANCH_SWITCH}\", {{\"name\": {}}})",
            cut(&name, PATH_ECHO_CHARS),
            json!(name)
        ),
        data: json!({"created": true}),
        undo: None,
    })
}

fn render_branch_switch(
    reply: Reply,
    input: &Value,
    _ctx: &RenderCtx,
) -> Result<ActOutcome, SurfaceError> {
    let RepoOutcome::BranchSwitched = outcome(reply, REPO_BRANCH_SWITCH, input)? else {
        return Err(unexpected_reply(REPO_BRANCH_SWITCH));
    };
    let name = name_param(input, "").unwrap_or_default();
    Ok(ActOutcome {
        text: format!("switched to branch {}", cut(&name, PATH_ECHO_CHARS)),
        data: json!({"switched": true}),
        undo: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ipc_repo::{BranchList, FileDiff, Hunk, RepoReply, RepoStatus, StatusEntry};

    const HASH: &str = "3f2a9c0d41e7b2a8";

    fn ctx() -> BindCtx {
        BindCtx::project(ProjectId(3))
    }

    fn render_ctx() -> RenderCtx {
        RenderCtx {
            now_ms: 1_800_000_000_000,
            rev: 9900,
            only_project: Some(ProjectId(3)),
            caller: None,
        }
    }

    fn ok(outcome: RepoOutcome) -> Reply {
        Reply::Repo(RepoReply {
            result: Ok(outcome),
        })
    }

    fn failed(err: RepoError) -> Reply {
        Reply::Repo(RepoReply { result: Err(err) })
    }

    fn entry(path: &str, index: StatusState, worktree: StatusState) -> StatusEntry {
        StatusEntry {
            path: path.into(),
            index,
            worktree,
            orig_path: None,
        }
    }

    fn hunk(hash: &str, header: &str, lines: &[&str]) -> Hunk {
        Hunk {
            index: 0,
            header: header.into(),
            hash: hash.into(),
            lines: lines.iter().map(|l| (*l).to_owned()).collect(),
        }
    }

    fn action(id: &str) -> &'static ActionSpec {
        ACTIONS.iter().find(|a| a.id == id).expect("action")
    }

    fn bound(id: &str, input: Value) -> Result<Request, SurfaceError> {
        (action(id).bind)(&input, &ctx())
    }

    fn hunk_request(op: StageOp) -> Request {
        Request::Repo(RepoRequest::Stage {
            project: ProjectId(3),
            mutation: op,
        })
    }

    fn hunk_ref(side: DiffSide) -> HunkRef {
        HunkRef {
            path: "a/b.rs".into(),
            side,
            hash: HASH.into(),
        }
    }

    #[test]
    fn repo_entries_bind_to_the_typed_requests() {
        assert_eq!(
            (RESOURCES[0].bind)(&json!({}), &ctx()),
            Ok(Request::Repo(RepoRequest::Status {
                project: ProjectId(3)
            }))
        );
        assert_eq!(
            (RESOURCES[1].bind)(
                &json!({"path": "src\\lib.rs", "staged": true, "project": 5}),
                &ctx()
            ),
            Ok(Request::Repo(RepoRequest::Diff {
                project: ProjectId(5),
                path: "src/lib.rs".into(),
                side: DiffSide::Staged,
            }))
        );
        assert_eq!(
            bound(REPO_STAGE, json!({"path": "./a//b.rs", "hunk": HASH})),
            Ok(hunk_request(StageOp::StageHunk {
                hunk: hunk_ref(DiffSide::Unstaged)
            }))
        );
        assert_eq!(
            bound(REPO_UNSTAGE, json!({"path": "a/b.rs", "hunk": HASH})),
            Ok(hunk_request(StageOp::UnstageHunk {
                hunk: hunk_ref(DiffSide::Staged)
            }))
        );
        assert_eq!(
            bound(REPO_DISCARD, json!({"path": "a/b.rs", "hunk": HASH})),
            Ok(hunk_request(StageOp::DiscardHunk {
                hunk: hunk_ref(DiffSide::Unstaged)
            }))
        );
        assert_eq!(
            bound(REPO_DISCARD, json!({"path": "a/b.rs"})),
            Ok(hunk_request(StageOp::DiscardFile {
                path: "a/b.rs".into()
            }))
        );
        assert_eq!(
            bound(REPO_COMMIT, json!({"message": "  fix it \n"})),
            Ok(Request::Repo(RepoRequest::Commit {
                project: ProjectId(3),
                message: "fix it".into(),
            }))
        );
        assert_eq!(
            bound(REPO_BRANCH_SWITCH, json!({"name": "main"})),
            Ok(Request::Repo(RepoRequest::SwitchBranch {
                project: ProjectId(3),
                name: "main".into(),
            }))
        );
    }

    #[test]
    fn paths_must_stay_inside_the_project() {
        for path in [
            "",
            ".",
            "/etc/passwd",
            "C:/Windows/system.ini",
            "C:\\Windows",
            "../outside.txt",
            "a/../../outside.txt",
            "a\\..\\..\\x",
            ".git/config",
            "sub/.GIT/hooks/pre-commit",
        ] {
            let err = bound(REPO_STAGE, json!({"path": path})).expect_err(path);
            assert_eq!(err.code, SurfaceErrorCode::BadInput, "{path}");
            let diff = (RESOURCES[1].bind)(&json!({"path": path}), &ctx());
            assert!(diff.is_err(), "{path}");
        }
        assert!(bound(REPO_STAGE, json!({"path": "src/.gitignore"})).is_ok());
    }

    #[test]
    fn hunk_ids_branch_names_and_messages_are_checked() {
        for hunk in ["3f2a", "zzzzzzzzzzzzzzzz", "3f2a9c0d41e7b2a8f"] {
            let err = bound(REPO_STAGE, json!({"path": "a.rs", "hunk": hunk})).expect_err(hunk);
            assert_eq!(err.code, SurfaceErrorCode::BadInput);
        }
        for name in ["", "  ", "-D", "two words", "tab\there"] {
            assert!(
                bound(REPO_BRANCH_CREATE, json!({"name": name})).is_err(),
                "{name:?}"
            );
        }
        assert!(bound(REPO_COMMIT, json!({"message": "   "})).is_err());
    }

    #[test]
    fn discard_is_destructive_and_names_the_window_path() {
        let spec = action(REPO_DISCARD);
        assert_eq!(spec.class, Class::Destructive);
        assert_eq!(spec.undo, Undo::Token);
        assert!(spec.person.is_some_and(|p| p.contains("Source control")));
        for other in [REPO_STAGE, REPO_UNSTAGE, REPO_COMMIT] {
            assert_eq!(action(other).class, Class::Write);
        }
    }

    #[test]
    fn status_and_diff_render() {
        let status = RepoStatus {
            branch: Some("main".into()),
            head: Some("5cde861a0b1c2d3e".into()),
            ahead: 2,
            behind: 0,
            entries: vec![
                entry(
                    "crates/forge-core/src/surface/repo.rs",
                    StatusState::Modified,
                    StatusState::Unmodified,
                ),
                entry(
                    "crates/forge-daemon/src/repo.rs",
                    StatusState::Unmodified,
                    StatusState::Modified,
                ),
                StatusEntry {
                    orig_path: Some("old.txt".into()),
                    ..entry("new.txt", StatusState::Renamed, StatusState::Unmodified)
                },
                entry("notes.txt", StatusState::Untracked, StatusState::Untracked),
                entry("clash.rs", StatusState::Conflicted, StatusState::Conflicted),
            ],
        };
        let clean = RepoStatus {
            branch: None,
            head: Some("5cde861".into()),
            ahead: 0,
            behind: 3,
            entries: Vec::new(),
        };
        let diff = FileDiff {
            path: "src/lib.rs".into(),
            side: DiffSide::Unstaged,
            binary: false,
            hunks: vec![
                hunk(
                    HASH,
                    "@@ -10,6 +10,8 @@ fn main",
                    &[" let a = 1;", "+let b = 2;"],
                ),
                hunk("0c9d1e2f3a4b5c6d", "@@ -40,3 +42,4 @@", &["-old", "+new"]),
            ],
        };
        let staged = FileDiff {
            side: DiffSide::Staged,
            hunks: vec![hunk("77aa77aa77aa77aa", "@@ -1 +1 @@", &["-x", "+y"])],
            ..diff.clone()
        };
        let binary = FileDiff {
            path: "logo.png".into(),
            side: DiffSide::Unstaged,
            hunks: Vec::new(),
            binary: true,
        };
        let branches = BranchList {
            current: Some("main".into()),
            branches: vec!["feature/x".into(), "main".into()],
        };
        let render = |index: usize, reply: Reply, params: Value| {
            (RESOURCES[index].render)(reply, &params, &render_ctx())
                .map_or_else(|e| e.to_text(), |o| o.text)
        };
        let texts = [
            render(0, ok(RepoOutcome::Status(status)), json!({})),
            render(0, ok(RepoOutcome::Status(clean)), json!({})),
            render(1, ok(RepoOutcome::Diff(diff)), json!({})),
            render(1, ok(RepoOutcome::Diff(staged)), json!({})),
            render(1, ok(RepoOutcome::Diff(binary)), json!({})),
            render(2, ok(RepoOutcome::Branches(branches)), json!({})),
        ];
        insta::assert_snapshot!(texts.join("\n---\n"));
    }

    #[test]
    fn long_diffs_and_statuses_stay_under_the_cap() {
        let lines: Vec<String> = (0..400)
            .map(|i| format!("+line number {i} {}", "x".repeat(150)))
            .collect();
        let many = FileDiff {
            path: "big.rs".into(),
            side: DiffSide::Unstaged,
            binary: false,
            hunks: (0..60u32)
                .map(|i| Hunk {
                    index: i,
                    header: format!("@@ -{i},1 +{i},2 @@"),
                    hash: format!("{i:016x}"),
                    lines: lines.clone(),
                })
                .collect(),
        };
        let out = (RESOURCES[1].render)(ok(RepoOutcome::Diff(many)), &json!({}), &render_ctx())
            .expect("render");
        assert!(out.text.len() <= CAP, "{}", out.text.len());
        assert!(out.text.contains("lines cut"));
        assert!(out.text.contains("more hunks, ids:"));
        assert!(out.text.contains("stage one: forge_do"));

        let status = RepoStatus {
            branch: Some("main".into()),
            head: None,
            ahead: 0,
            behind: 0,
            entries: (0..500)
                .map(|i| {
                    entry(
                        &format!("dir/file-{i}.txt"),
                        StatusState::Untracked,
                        StatusState::Untracked,
                    )
                })
                .collect(),
        };
        let out = (RESOURCES[0].render)(ok(RepoOutcome::Status(status)), &json!({}), &render_ctx())
            .expect("render");
        assert!(out.text.len() <= CAP, "{}", out.text.len());
        assert!(out.text.contains("more paths"));
    }

    #[test]
    fn stage_answers_render_an_unstage_undo() {
        let done = ok(RepoOutcome::Changed(ChangeOutcome {
            changed: true,
            safety_ref: None,
        }));
        let input = json!({"path": "src/lib.rs", "hunk": HASH});
        let out = (action(REPO_STAGE).render)(done.clone(), &input, &render_ctx()).expect("render");
        assert_eq!(out.text, "staged hunk 3f2a9c0d of src/lib.rs");
        let undo = out.undo.expect("undo");
        assert_eq!(
            undo,
            r#"forge_do("repo.unstage", {"path": "src/lib.rs"}) reverts the whole file; for this hunk alone add "hunk" with its staged-side id from forge_read("repo.diff", {"path": "src/lib.rs", "staged": true})"#
        );

        let file = json!({"path": "src\\lib.rs"});
        let out = (action(REPO_STAGE).render)(done, &file, &render_ctx()).expect("render");
        assert_eq!(out.text, "staged src/lib.rs");
        assert_eq!(
            out.undo.as_deref(),
            Some(r#"forge_do("repo.unstage", {"path": "src/lib.rs"})"#)
        );

        let noop = ok(RepoOutcome::Changed(ChangeOutcome {
            changed: false,
            safety_ref: None,
        }));
        let out = (action(REPO_STAGE).render)(noop, &file, &render_ctx()).expect("render");
        assert_eq!(out.undo, None);

        let discarded = ok(RepoOutcome::Changed(ChangeOutcome {
            changed: true,
            safety_ref: Some("refs/forge/safety/1".into()),
        }));
        let out = (action(REPO_DISCARD).render)(discarded, &file, &render_ctx()).expect("render");
        assert_eq!(
            out.text,
            "discarded src/lib.rs; safety ref refs/forge/safety/1"
        );
        assert_eq!(
            out.undo.as_deref(),
            Some(r#"git restore --source=refs/forge/safety/1 -- "src/lib.rs""#)
        );
    }

    #[test]
    fn repo_replies_echo_the_asked_values_cut_and_one_lined() {
        let done = ok(RepoOutcome::Changed(ChangeOutcome {
            changed: true,
            safety_ref: None,
        }));
        let long = format!("dir/{}\nline two.rs", "x".repeat(400));
        let out = (action(REPO_UNSTAGE).render)(done, &json!({"path": long}), &render_ctx())
            .expect("render");
        assert!(!out.text.contains('\n'), "{}", out.text);
        assert!(out.text.starts_with("unstaged dir/xxx"), "{}", out.text);
        assert!(out.text.ends_with('…'), "{}", out.text);
        assert!(out.text.chars().count() <= 130, "{}", out.text);
        let undo = out.undo.expect("undo");
        assert!(!undo.contains('\n'), "{undo}");
        assert!(undo.contains(r"\nline two.rs"), "{undo}");

        let committed = ok(RepoOutcome::Committed {
            oid: "1a2b3c4d5e6f".into(),
        });
        let message = format!("Fix the tab strip {}\n\nbody secret text", "y".repeat(200));
        let out =
            (action(REPO_COMMIT).render)(committed, &json!({"message": message}), &render_ctx())
                .expect("render");
        assert!(
            out.text
                .starts_with("committed 1a2b3c4 \"Fix the tab strip yyy"),
            "{}",
            out.text
        );
        assert!(!out.text.contains("body secret"), "{}", out.text);
        assert!(out.text.chars().count() <= 90, "{}", out.text);

        let stale = (action(REPO_STAGE).render)(
            failed(RepoError::Stale),
            &json!({"path": "src/lib.rs"}),
            &render_ctx(),
        )
        .expect_err("stale");
        assert_eq!(
            stale.next.as_deref(),
            Some(r#"forge_read("repo.diff", {"path": "src/lib.rs"})"#)
        );

        let created = (action(REPO_BRANCH_CREATE).render)(
            ok(RepoOutcome::BranchCreated),
            &json!({"name": "fix/tab-strip"}),
            &render_ctx(),
        )
        .expect("render");
        assert_eq!(
            created.text,
            r#"created branch fix/tab-strip at HEAD; switch to it: forge_do("repo.branch.switch", {"name": "fix/tab-strip"})"#
        );
    }

    #[test]
    fn repo_errors_teach() {
        let errors = [
            RepoError::Stale,
            RepoError::IndexLocked,
            RepoError::BusyProject,
            RepoError::NotARepo,
            RepoError::Refused("working tree has uncommitted changes".into()),
            RepoError::Refused("not a valid Forge head branch: x".into()),
        ];
        let texts: Vec<String> = errors
            .into_iter()
            .map(|err| {
                (action(REPO_STAGE).render)(
                    failed(err),
                    &json!({"path": "src/lib.rs"}),
                    &render_ctx(),
                )
                .map_or_else(|e| e.to_text(), |o| o.text)
            })
            .collect();
        insta::assert_snapshot!(texts.join("\n---\n"));
    }

    #[test]
    fn wrong_replies_are_internal_errors() {
        let input = json!({"message": "x"});
        let err =
            (action(REPO_COMMIT).render)(Reply::Pong, &input, &render_ctx()).expect_err("wrong");
        assert_eq!(err.code, SurfaceErrorCode::Internal);
        let err =
            (action(REPO_COMMIT).render)(ok(RepoOutcome::BranchCreated), &input, &render_ctx())
                .expect_err("wrong");
        assert_eq!(err.code, SurfaceErrorCode::Internal);
    }
}
