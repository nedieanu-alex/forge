use super::exposure::Exposure;
use super::spec::{ActionSpec, EventSpec, ResourceSpec};

pub const FEATURE: &str = "terminal";
pub const TERMINALS: &str = "terminals";
pub const TERMINAL: &str = "terminal";
pub const TERMINAL_OUTPUT: &str = "terminal.output";
pub const TERMINAL_RUN: &str = "terminal.run";
pub const TERMINAL_OPEN: &str = "terminal.open";
pub const TERMINAL_INPUT: &str = "terminal.input";
pub const TERMINAL_CLOSE: &str = "terminal.close";

pub const EXPOSE_LIST: Exposure = Exposure::LaterResource(TERMINALS);
pub const EXPOSE_STATE: Exposure = Exposure::LaterResource(TERMINAL);
pub const EXPOSE_OUTPUT: Exposure = Exposure::LaterResource(TERMINAL_OUTPUT);
pub const EXPOSE_RUN: Exposure = Exposure::LaterAction(TERMINAL_RUN);
pub const EXPOSE_OPEN: Exposure = Exposure::LaterAction(TERMINAL_OPEN);
pub const EXPOSE_INPUT: Exposure = Exposure::LaterAction(TERMINAL_INPUT);
pub const EXPOSE_CLOSE: Exposure = Exposure::LaterAction(TERMINAL_CLOSE);

pub const LATER: &[&str] = &[
    TERMINALS,
    TERMINAL,
    TERMINAL_OUTPUT,
    TERMINAL_RUN,
    TERMINAL_OPEN,
    TERMINAL_INPUT,
    TERMINAL_CLOSE,
];

pub static ACTIONS: [ActionSpec; 0] = [];
pub static RESOURCES: [ResourceSpec; 0] = [];
pub static EVENTS: [EventSpec; 0] = [];
