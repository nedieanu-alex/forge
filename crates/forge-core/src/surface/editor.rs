use super::exposure::Exposure;
use super::spec::{ActionSpec, EventSpec, ResourceSpec};

pub const FEATURE: &str = "editor";
pub const EDITOR_OPEN: &str = "editor.open";

pub const EXPOSE_OPEN: Exposure = Exposure::LaterAction(EDITOR_OPEN);

pub const LATER: &[&str] = &[EDITOR_OPEN];

pub static ACTIONS: [ActionSpec; 0] = [];
pub static RESOURCES: [ResourceSpec; 0] = [];
pub static EVENTS: [EventSpec; 0] = [];
