use super::exposure::Exposure;
use super::spec::{ActionSpec, EventSpec, ResourceSpec};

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

pub const EXPOSE_STATUS: Exposure = Exposure::LaterResource(REPO_STATUS);
pub const EXPOSE_DIFF: Exposure = Exposure::LaterResource(REPO_DIFF);
pub const EXPOSE_BRANCHES: Exposure = Exposure::LaterResource(REPO_BRANCHES);
pub const EXPOSE_STAGE: Exposure = Exposure::LaterAction(REPO_STAGE);
pub const EXPOSE_UNSTAGE: Exposure = Exposure::LaterAction(REPO_UNSTAGE);
pub const EXPOSE_DISCARD: Exposure = Exposure::LaterAction(REPO_DISCARD);
pub const EXPOSE_COMMIT: Exposure = Exposure::LaterAction(REPO_COMMIT);
pub const EXPOSE_BRANCH_CREATE: Exposure = Exposure::LaterAction(REPO_BRANCH_CREATE);
pub const EXPOSE_BRANCH_SWITCH: Exposure = Exposure::LaterAction(REPO_BRANCH_SWITCH);

pub const LATER: &[&str] = &[
    REPO_STATUS,
    REPO_DIFF,
    REPO_BRANCHES,
    REPO_STAGE,
    REPO_UNSTAGE,
    REPO_DISCARD,
    REPO_COMMIT,
    REPO_BRANCH_CREATE,
    REPO_BRANCH_SWITCH,
];

pub static ACTIONS: [ActionSpec; 0] = [];
pub static RESOURCES: [ResourceSpec; 0] = [];
pub static EVENTS: [EventSpec; 0] = [];
