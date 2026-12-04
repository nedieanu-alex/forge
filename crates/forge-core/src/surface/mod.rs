pub mod error;
pub mod schema;
pub mod spec;

pub use error::{SurfaceError, SurfaceErrorCode, nearest};
pub use schema::{Prop, Schema, SchemaViolation, Ty};
pub use spec::{
    ActOutcome, ActionSpec, BindCtx, Class, EventSpec, ReadOutcome, RenderCtx, ResourceSpec, Scope,
    Undo, WaitOutcome,
};
