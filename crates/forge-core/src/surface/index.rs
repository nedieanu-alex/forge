use super::exposure::Exposure;
use super::spec::{ActionSpec, EventSpec, ResourceSpec};

pub const FEATURE: &str = "index";
pub const INDEX_STATUS: &str = "index.status";
pub const INDEX_REFRESH: &str = "index.refresh";

pub const EXPOSE_STATUS: Exposure = Exposure::LaterResource(INDEX_STATUS);
pub const EXPOSE_REFRESH: Exposure = Exposure::LaterAction(INDEX_REFRESH);

pub const LATER: &[&str] = &[INDEX_STATUS, INDEX_REFRESH];

pub static ACTIONS: [ActionSpec; 0] = [];
pub static RESOURCES: [ResourceSpec; 0] = [];
pub static EVENTS: [EventSpec; 0] = [];
