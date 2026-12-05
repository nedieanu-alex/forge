use super::exposure::Exposure;
use super::spec::{ActionSpec, EventSpec, ResourceSpec};

pub const FEATURE: &str = super::sessions::FEATURE;
pub const SESSION_COMPACT: &str = "session.compact";

pub const EXPOSE_COMPACT: Exposure = Exposure::LaterAction(SESSION_COMPACT);

pub const LATER: &[&str] = &[SESSION_COMPACT];

pub static ACTIONS: [ActionSpec; 0] = [];
pub static RESOURCES: [ResourceSpec; 0] = [];
pub static EVENTS: [EventSpec; 0] = [];
