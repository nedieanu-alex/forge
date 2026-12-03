//! Agent-browser support: Chrome for Testing pins and install, launch policy, CDP seam and
//! sign-in seam. The browser service itself is built on these primitives in the next slice.

pub mod cdp;
pub mod fake_cdp;
pub mod install;
pub mod launch;
pub mod pins;
pub mod policy;
pub mod signin;

pub use cdp::{BoxFuture, CdpError, CdpEvent, CdpLink, CdpSession, WsCdpLink};
pub use fake_cdp::FakeCdp;
pub use signin::{NoSignIns, SignIns};
