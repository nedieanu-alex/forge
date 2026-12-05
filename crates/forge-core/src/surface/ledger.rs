use super::exposure::Exposure;
use super::spec::{ActionSpec, EventSpec, ResourceSpec};

pub const FEATURE: &str = super::sessions::FEATURE;
pub const SESSION_CONTEXT: &str = "session.context";
pub const SESSION_LEDGER: &str = "session.ledger";
pub const SESSION_LEDGER_PATCH: &str = "session.ledger.patch";

pub const EXPOSE_CONTEXT: Exposure = Exposure::LaterResource(SESSION_CONTEXT);
pub const EXPOSE_LEDGER: Exposure = Exposure::LaterResource(SESSION_LEDGER);
pub const EXPOSE_PATCH: Exposure = Exposure::LaterAction(SESSION_LEDGER_PATCH);

pub const LATER: &[&str] = &[SESSION_CONTEXT, SESSION_LEDGER, SESSION_LEDGER_PATCH];

pub static ACTIONS: [ActionSpec; 0] = [];
pub static RESOURCES: [ResourceSpec; 0] = [];
pub static EVENTS: [EventSpec; 0] = [];
