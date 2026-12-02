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
        let dir = self.0.join("logs");
        if dir.exists() && !dir.is_dir() {
            return Err(PathsError::NotADirectory(dir));
        }
        std::fs::create_dir_all(&dir).map_err(|source| PathsError::Create {
            path: dir.clone(),
            source,
        })?;
        Ok(dir)
    }
}
