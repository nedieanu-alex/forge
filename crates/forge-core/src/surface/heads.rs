use super::exposure::Exposure;
use super::spec::{ActionSpec, EventSpec, ResourceSpec};

pub const FEATURE: &str = "heads";
pub const HEAD_DIFF: &str = "head.diff";

pub const EXPOSE_DIFF: Exposure = Exposure::LaterResource(HEAD_DIFF);

pub const LATER: &[&str] = &[HEAD_DIFF];

pub static ACTIONS: [ActionSpec; 0] = [];
pub static RESOURCES: [ResourceSpec; 0] = [];
pub static EVENTS: [EventSpec; 0] = [];
