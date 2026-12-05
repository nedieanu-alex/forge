use forge_core::SessionId;
use forge_core::ipc::{IpcError, IpcErrorCode, Reply};

use crate::server::Shared;

pub(crate) async fn transcript(
    _shared: &Shared,
    _session: SessionId,
    _before: Option<u32>,
    _turns: u8,
    _full_turn: Option<u32>,
) -> Result<Reply, IpcError> {
    Err(IpcError {
        code: IpcErrorCode::Internal,
        message: "not built yet".into(),
    })
}
