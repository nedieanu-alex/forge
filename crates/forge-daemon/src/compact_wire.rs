use forge_core::SessionId;
use forge_core::ipc::{IpcError, IpcErrorCode, Reply};

use crate::server::Shared;

pub(crate) async fn compact(
    _shared: &Shared,
    _session: SessionId,
    _keep_turns: u8,
    _then: Option<String>,
) -> Result<Reply, IpcError> {
    Err(IpcError {
        code: IpcErrorCode::Internal,
        message: "not built yet".into(),
    })
}
