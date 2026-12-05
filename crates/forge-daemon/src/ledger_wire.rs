use forge_core::SessionId;
use forge_core::ipc::{IpcError, IpcErrorCode, Reply};
use forge_core::ledger::LedgerPatch;

use crate::server::Shared;

fn not_built() -> IpcError {
    IpcError {
        code: IpcErrorCode::Internal,
        message: "not built yet".into(),
    }
}

pub(crate) async fn ledger(_shared: &Shared, _session: SessionId) -> Result<Reply, IpcError> {
    Err(not_built())
}

pub(crate) async fn patch_ledger(
    _shared: &Shared,
    _session: SessionId,
    _rev: Option<u64>,
    _patch: LedgerPatch,
) -> Result<Reply, IpcError> {
    Err(not_built())
}

pub(crate) async fn context(_shared: &Shared, _session: SessionId) -> Result<Reply, IpcError> {
    Err(not_built())
}
