use super::exposure::Exposure;
use super::spec::{ActionSpec, EventSpec, ResourceSpec};

pub const FEATURE: &str = "engines";
pub const ENGINES: &str = "engines";
pub const ENGINE_OPTIONS: &str = "engine.options";

pub const EXPOSE_ENGINES: Exposure = Exposure::LaterResource(ENGINES);
pub const EXPOSE_OPTIONS: Exposure = Exposure::LaterResource(ENGINE_OPTIONS);

pub const LATER: &[&str] = &[ENGINES, ENGINE_OPTIONS];

pub static ACTIONS: [ActionSpec; 0] = [];
pub static RESOURCES: [ResourceSpec; 0] = [];
pub static EVENTS: [EventSpec; 0] = [];
