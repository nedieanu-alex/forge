use super::exposure::Exposure;
use super::spec::{ActionSpec, EventSpec, ResourceSpec};

pub const FEATURE: &str = "settings";
pub const SETTINGS: &str = "settings";
pub const SETTINGS_SET: &str = "settings.set";

pub const EXPOSE_READ: Exposure = Exposure::LaterResource(SETTINGS);
pub const EXPOSE_SET: Exposure = Exposure::LaterAction(SETTINGS_SET);

pub const LATER: &[&str] = &[SETTINGS, SETTINGS_SET];

pub static ACTIONS: [ActionSpec; 0] = [];
pub static RESOURCES: [ResourceSpec; 0] = [];
pub static EVENTS: [EventSpec; 0] = [];
