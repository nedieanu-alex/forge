//! Plan/quota usage reader seam.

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

/// A reader only when the engine documents a headless quota source. Forge never scrapes
/// account pages.
pub fn reader_for(_kind: EngineKind) -> Option<Box<dyn PlanUsageReader>> {
    None
}
