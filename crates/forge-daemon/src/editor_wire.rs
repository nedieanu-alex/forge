use forge_core::ProjectId;
use forge_core::ipc::{IpcError, IpcErrorCode, Reply};

use crate::server::Shared;

pub(crate) async fn open(
    _shared: &Shared,
    _project: ProjectId,
    _path: String,
    _line: Option<u32>,
) -> Result<Reply, IpcError> {
    Err(IpcError {
        code: IpcErrorCode::Internal,
        message: "not built yet".into(),
    })
}
