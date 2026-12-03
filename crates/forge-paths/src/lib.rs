//! Every path Forge uses. This crate is the only place that builds paths; no other crate
//! builds an OS home/AppData path itself, and this crate never computes one either: every
//! folder is derived from a folder the user chose (for example `--data-dir`).

use std::io;
use std::path::{Path, PathBuf};

/// Errors from resolving or creating Forge folders.
#[derive(Debug, thiserror::Error)]
pub enum PathsError {
    /// A folder could not be created.
    #[error("cannot create folder {path}: {source}")]
    Create {
        /// The folder that could not be created.
        path: PathBuf,
        /// The underlying I/O error.
        #[source]
        source: io::Error,
    },
    /// The given path exists but is not a folder.
    #[error("{0} exists but is not a folder")]
    NotADirectory(PathBuf),
    /// The current directory could not be read (needed to absolutize a relative path).
    #[error("cannot read the current directory: {0}")]
    CurrentDir(#[source] io::Error),
    /// The data-folder pointer file could not be read, written or removed.
    #[error("data folder pointer file {path}: {source}")]
    Pointer {
        /// The pointer file.
        path: PathBuf,
        /// The underlying I/O error.
        #[source]
        source: io::Error,
    },
    /// The Unix socket path would exceed the OS limit (103 bytes).
    #[error("socket path is longer than {MAX_SOCKET_PATH_BYTES} bytes: {0:?}")]
    SocketPathTooLong(PathBuf),
    /// A path that must be absolute was not.
    #[error("{0} is not an absolute path")]
    NotAbsolute(PathBuf),
    /// A path lies outside the folders Forge may write to.
    #[error("{0} is outside the folders Forge may use")]
    OutsideAllowedRoots(PathBuf),
    /// The install map file could not be parsed or serialized.
    #[error("install map {path}: {source}")]
    InstallMap {
        /// The install map file.
        path: PathBuf,
        /// The JSON error.
        #[source]
        source: serde_json::Error,
    },
    /// A public API received a value outside its contract.
    #[error("invalid {0}")]
    InvalidInput(&'static str),
    /// A file operation failed.
    #[error("{path}: {source}")]
    Io {
        /// The path involved.
        path: PathBuf,
        /// The underlying I/O error.
        #[source]
        source: io::Error,
    },
}

pub mod cwatch;
pub mod fence;
pub mod install_map;
pub mod os;
pub mod project;
pub mod resolve;

/// Longest Unix socket path accepted (macOS `sun_path` is 104 bytes including the NUL).
pub const MAX_SOCKET_PATH_BYTES: usize = 103;

/// Where the daemon listens: a named pipe on Windows, a Unix socket elsewhere.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum IpcEndpoint {
    /// Full pipe name, `\\.\pipe\forge-<hash>`.
    Pipe(String),
    /// Socket file inside `<data>/ipc`.
    Socket(PathBuf),
}

/// The pipe name for a data folder: `\\.\pipe\forge-<16 hex>`, FNV-1a-64 over the lowercased
/// path with `/` read as `\`, so the same folder always maps to the same name.
pub fn pipe_name_for(root: &Path) -> String {
    let text = root.to_string_lossy().to_lowercase().replace('/', "\\");
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in text.trim_end_matches('\\').bytes() {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!(r"\\.\pipe\forge-{hash:016x}")
}

/// The socket path for a data folder, or `SocketPathTooLong`.
pub fn socket_path_for(root: &Path) -> Result<PathBuf, PathsError> {
    let path = root.join("ipc").join("forge.sock");
    if path.as_os_str().len() > MAX_SOCKET_PATH_BYTES {
        return Err(PathsError::SocketPathTooLong(path));
    }
    Ok(path)
}

/// The Forge data folder chosen by the user (`--data-dir`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DataDir(PathBuf);

impl DataDir {
    /// Resolve the folder given on the command line: make it absolute against the current
    /// directory, create it if missing, and reject a path that is a file.
    pub fn from_flag(path: &Path) -> Result<DataDir, PathsError> {
        let absolute = if path.is_absolute() {
            path.to_path_buf()
        } else {
            std::env::current_dir()
                .map_err(PathsError::CurrentDir)?
                .join(path)
        };
        if absolute.exists() && !absolute.is_dir() {
            return Err(PathsError::NotADirectory(absolute));
        }
        std::fs::create_dir_all(&absolute).map_err(|source| PathsError::Create {
            path: absolute.clone(),
            source,
        })?;
        Ok(DataDir(absolute))
    }

    /// The data folder itself.
    pub fn root(&self) -> &Path {
        &self.0
    }

    /// `<root>/logs`, created if missing.
    pub fn logs_dir(&self) -> Result<PathBuf, PathsError> {
        self.sub_dir("logs")
    }

    fn sub_dir(&self, name: &str) -> Result<PathBuf, PathsError> {
        let dir = self.0.join(name);
        if dir.exists() && !dir.is_dir() {
            return Err(PathsError::NotADirectory(dir));
        }
        std::fs::create_dir_all(&dir).map_err(|source| PathsError::Create {
            path: dir.clone(),
            source,
        })?;
        Ok(dir)
    }

    /// `<root>/forge.db`.
    pub fn db_path(&self) -> PathBuf {
        self.0.join("forge.db")
    }

    /// `<root>/ipc`, created if missing.
    ///
    /// The folder is private to the current user (0700 / owner-only DACL); the restriction is
    /// re-applied on every call so a folder made by an older build is fixed.
    pub fn ipc_dir(&self) -> Result<PathBuf, PathsError> {
        let dir = self.sub_dir("ipc")?;
        os::restrict_to_owner(&dir).map_err(|source| PathsError::Io {
            path: dir.clone(),
            source,
        })?;
        Ok(dir)
    }

    /// `<root>/ipc/token`.
    pub fn token_path(&self) -> PathBuf {
        self.0.join("ipc").join("token")
    }

    /// `<root>/ipc/daemon.lock`.
    pub fn lock_path(&self) -> PathBuf {
        self.0.join("ipc").join("daemon.lock")
    }

    /// The IPC endpoint for this data folder (pipe on Windows, socket elsewhere).
    pub fn ipc_endpoint(&self) -> Result<IpcEndpoint, PathsError> {
        #[cfg(windows)]
        {
            Ok(IpcEndpoint::Pipe(pipe_name_for(&self.0)))
        }
        #[cfg(not(windows))]
        {
            Ok(IpcEndpoint::Socket(socket_path_for(&self.0)?))
        }
    }

    /// `<root>/installs.json`.
    pub fn installs_path(&self) -> PathBuf {
        self.0.join("installs.json")
    }

    /// `<root>/tmp`, created if missing.
    pub fn tmp_dir(&self) -> Result<PathBuf, PathsError> {
        self.sub_dir("tmp")
    }

    /// `<root>/cache`, created if missing.
    pub fn cache_dir(&self) -> Result<PathBuf, PathsError> {
        self.sub_dir("cache")
    }

    /// `<root>/tools`, created if missing.
    pub fn tools_dir(&self) -> Result<PathBuf, PathsError> {
        self.sub_dir("tools")
    }
}
