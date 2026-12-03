//! Agent-browser support: Chrome for Testing pins and install, launch policy, CDP seam,
//! sign-in seam and the service that owns browser state.

mod actions;
pub mod cdp;
pub mod fake_cdp;
mod host;
pub mod install;
pub mod launch;
mod record;
mod redact;
pub mod service;
mod snapshot;
mod steps;
mod tab;

pub mod pins;
pub mod policy;
pub mod signin;

pub use cdp::{BoxFuture, CdpError, CdpEvent, CdpLink, CdpSession, WsCdpLink};
pub use fake_cdp::FakeCdp;
pub use service::{BrowserService, BrowserServiceConfig, BrowserSub, Caller};
pub use signin::{NoSignIns, SignIns};
