use forge_core::ProjectId;
use forge_core::ipc::{IpcError, IpcErrorCode, Reply};
use forge_core::ipc_settings::SettingSet;

use crate::server::Shared;

fn not_built() -> IpcError {
    IpcError {
        code: IpcErrorCode::Internal,
        message: "not built yet".into(),
    }
}

pub(crate) async fn read(_shared: &Shared, _project: ProjectId) -> Result<Reply, IpcError> {
    Err(not_built())
}

pub(crate) async fn set(_shared: &Shared, _set: SettingSet) -> Result<Reply, IpcError> {
    Err(not_built())
}
