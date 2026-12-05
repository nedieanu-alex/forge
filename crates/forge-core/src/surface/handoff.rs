use super::exposure::Exposure;
use super::spec::{ActionSpec, EventSpec, ResourceSpec};

pub const FEATURE: &str = super::sessions::FEATURE;
pub const SESSION_HANDOFF: &str = "session.handoff";
pub const SESSION_FORK: &str = "session.fork";

pub const EXPOSE_HANDOFF: Exposure = Exposure::LaterAction(SESSION_HANDOFF);
pub const EXPOSE_FORK: Exposure = Exposure::LaterAction(SESSION_FORK);

pub const LATER: &[&str] = &[SESSION_HANDOFF, SESSION_FORK];

pub static ACTIONS: [ActionSpec; 0] = [];
pub static RESOURCES: [ResourceSpec; 0] = [];
pub static EVENTS: [EventSpec; 0] = [];
