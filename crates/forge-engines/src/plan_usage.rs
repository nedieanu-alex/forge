//! Plan/quota usage reader seam.
//!
//! M2 research found no documented headless provider-quota command for the supported
//! CLIs. Claude reports plan usage only inside its turn stream, so there is no
//! independent reader implementation here yet.

use forge_core::engine::{EngineKind, PlanUsage};

use crate::backend::BoxFuture;
use crate::error::EngineError;

/// A documented headless plan/quota reader for one engine.
pub trait PlanUsageReader: Send + Sync {
    /// Which engine account this reader describes.
    fn engine(&self) -> EngineKind;
    /// Read one current usage snapshot.
    fn read<'a>(&'a self) -> BoxFuture<'a, Result<PlanUsage, EngineError>>;
}

/// Return a reader only when the engine documents a headless quota source. M2 has no
/// such source for the supported engines, and Forge never scrapes account pages.
pub fn reader_for(_kind: EngineKind) -> Option<Box<dyn PlanUsageReader>> {
    None
}
