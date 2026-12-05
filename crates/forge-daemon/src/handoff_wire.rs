use forge_core::SessionId;
use forge_core::ipc::{IpcError, IpcErrorCode, Reply};
use forge_core::ipc_session::HandoffSpec;

use crate::server::Shared;

fn not_built() -> IpcError {
    IpcError {
        code: IpcErrorCode::Internal,
        message: "not built yet".into(),
    }
}

pub(crate) async fn handoff(_shared: &Shared, _spec: HandoffSpec) -> Result<Reply, IpcError> {
    Err(not_built())
}

pub(crate) async fn fork(
    _shared: &Shared,
    _session: SessionId,
    _title: Option<String>,
    _brief: Option<String>,
) -> Result<Reply, IpcError> {
    Err(not_built())
}
