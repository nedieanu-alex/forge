//! Agent bridge and its test implementation.

pub mod port;
pub mod state;

pub use port::{
    AgentPort, DRAIN_MAX_EVENTS, FakeAgentCall, FakeLog, FakePort, PortCommandId, PortConnection,
    PortEvent, PortOperation, PortOutcome,
};
