//! Single-instance guard: an exclusive lock on `<data>/ipc/daemon.lock`.

use std::fs::{File, OpenOptions, TryLockError};

use forge_paths::DataDir;

use crate::DaemonError;

/// Held for the daemon's lifetime; the OS releases it if the process dies.
#[derive(Debug)]
pub struct InstanceLock {
    _file: File,
}

impl InstanceLock {
    /// Take the lock, or `AlreadyRunning` if another daemon holds it.
    pub fn acquire(data: &DataDir) -> Result<Self, DaemonError> {
        data.ipc_dir()?;
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(data.lock_path())?;
        match file.try_lock() {
            Ok(()) => Ok(Self { _file: file }),
            Err(TryLockError::WouldBlock) => Err(DaemonError::AlreadyRunning),
            Err(TryLockError::Error(err)) => Err(DaemonError::Io(err)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    fn data(name: &str) -> DataDir {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../target/unit-tmp")
            .join(format!("lock-{name}"));
        let _ = std::fs::remove_dir_all(&root);
        DataDir::from_flag(&root).unwrap()
    }

    #[test]
    fn second_acquire_is_refused_until_first_drops() {
        let data = data("second");
        let first = InstanceLock::acquire(&data).unwrap();
        assert!(matches!(
            InstanceLock::acquire(&data),
            Err(DaemonError::AlreadyRunning)
        ));
        drop(first);
        assert!(InstanceLock::acquire(&data).is_ok());
    }
}
