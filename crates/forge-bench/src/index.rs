//! Index-side helpers for the benchmark: InstallMap resolution plus the file scanning the
//! no-index arm uses. Benchmarked indexing itself goes through the real `forge_index::Index`
//! trait.

use std::path::{Path, PathBuf};
use std::time::Instant;

use forge_core::index::IndexError;
use forge_paths::DataDir;
use forge_paths::install_map::InstallMap;

use crate::BenchError;

/// A CodeGraph binary resolved for one benchmark run.
#[derive(Debug, Clone)]
pub struct ResolvedCodeGraph {
    /// Validated installed executable.
    pub binary: forge_index::InstalledBinary,
    /// Version recorded for the install, inferred from its folder, or the supported pin.
    pub version: String,
    /// InstallMap folder when the binary came from a recorded install.
    pub install_dir: Option<PathBuf>,
}

/// Resolve the benchmark's CodeGraph binary. An explicit `--codegraph-bin` wins; otherwise
/// only a binary recorded in Forge's InstallMap is used. This function never downloads and
/// never probes PATH.
pub fn resolve_codegraph_install(
    data: Option<&DataDir>,
    explicit: Option<&Path>,
) -> Result<Option<ResolvedCodeGraph>, BenchError> {
    if let Some(explicit) = explicit {
        return resolve_explicit_binary(data, explicit);
    }
    let Some(data) = data else {
        return Ok(None);
    };
    let map = InstallMap::open(data).map_err(|err| BenchError::Paths(err.to_string()))?;
    for record in map.list().iter().rev() {
        if record.name != "codegraph" {
            continue;
        }
        let Some(binary_path) = forge_index::install::locate_binary(&record.path) else {
            continue;
        };
        let Ok(binary) = forge_index::InstalledBinary::new(binary_path) else {
            continue;
        };
        return Ok(Some(ResolvedCodeGraph {
            version: record.version.clone().unwrap_or_else(|| {
                infer_version_from_path(binary.path()).unwrap_or_else(pinned_version)
            }),
            binary,
            install_dir: Some(record.path.clone()),
        }));
    }
    Ok(None)
}

fn resolve_explicit_binary(
    data: Option<&DataDir>,
    path: &Path,
) -> Result<Option<ResolvedCodeGraph>, BenchError> {
    let absolute = absolutize(path)?;
    let binary = match forge_index::InstalledBinary::new(absolute) {
        Ok(binary) => binary,
        Err(IndexError::NotInstalled) => return Ok(None),
        Err(err) => return Err(index_error(err)),
    };
    let recorded = data.and_then(|data| {
        let map = InstallMap::open(data).ok()?;
        map.list().iter().rev().find_map(|record| {
            (record.name == "codegraph" && path_within(binary.path(), &record.path))
                .then(|| (record.version.clone(), record.path.clone()))
        })
    });
    let version = recorded
        .as_ref()
        .and_then(|(version, _)| version.clone())
        .or_else(|| infer_version_from_path(binary.path()))
        .unwrap_or_else(pinned_version);
    Ok(Some(ResolvedCodeGraph {
        binary,
        version,
        install_dir: recorded.map(|(_, path)| path),
    }))
}

fn pinned_version() -> String {
    forge_index::pins::CODEGRAPH_VERSION.to_string()
}

fn absolutize(path: &Path) -> Result<PathBuf, BenchError> {
    if path.is_absolute() {
        return Ok(path.to_path_buf());
    }
    let cwd = std::env::current_dir().map_err(|source| BenchError::Io {
        path: PathBuf::from("."),
        source,
    })?;
    Ok(cwd.join(path))
}

fn path_within(path: &Path, root: &Path) -> bool {
    let normalize = |path: &Path| {
        path.components()
            .map(|part| {
                let text = part.as_os_str().to_string_lossy().into_owned();
                if cfg!(windows) {
                    text.to_lowercase()
                } else {
                    text
                }
            })
            .collect::<Vec<_>>()
    };
    let path = normalize(path);
    let root = normalize(root);
    path.len() > root.len() && path[..root.len()] == root[..]
}

fn infer_version_from_path(path: &Path) -> Option<String> {
    path.ancestors()
        .filter_map(|part| part.file_name())
        .filter_map(|name| {
            name.to_string_lossy()
                .strip_prefix("codegraph-")
                .map(str::to_string)
        })
        .next()
}

pub(crate) fn index_error(err: IndexError) -> BenchError {
    match err {
        IndexError::NotInstalled => BenchError::IndexNotInstalled,
        other => BenchError::Index(other.to_string()),
    }
}

pub(crate) fn repo_root(path: &Path) -> Result<forge_core::index::RepoRoot, BenchError> {
    forge_core::index::RepoRoot::new(path).map_err(|err| BenchError::Index(err.to_string()))
}

/// A text file in a repository copy.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SourceFile {
    pub(crate) relative: String,
    pub(crate) absolute: PathBuf,
}

pub(crate) fn scan_files(root: &Path) -> Result<Vec<SourceFile>, BenchError> {
    let mut out = Vec::new();
    scan_dir(root, root, &mut out)?;
    out.sort_by(|a, b| a.relative.cmp(&b.relative));
    Ok(out)
}

fn scan_dir(root: &Path, dir: &Path, out: &mut Vec<SourceFile>) -> Result<(), BenchError> {
    let entries = std::fs::read_dir(dir).map_err(crate::io_error(dir.to_path_buf()))?;
    for entry in entries {
        let entry = entry.map_err(crate::io_error(dir.to_path_buf()))?;
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().into_owned();
        if matches!(
            name.as_str(),
            ".git" | ".forge" | ".codegraph" | "target" | "node_modules"
        ) {
            continue;
        }
        let file_type = entry.file_type().map_err(crate::io_error(path.clone()))?;
        if file_type.is_dir() {
            scan_dir(root, &path, out)?;
        } else if file_type.is_file() && is_text_name(&name) {
            let relative = path
                .strip_prefix(root)
                .map_err(|_| {
                    BenchError::Index(format!("{} is outside the repo copy", path.display()))
                })?
                .to_string_lossy()
                .replace('\\', "/");
            out.push(SourceFile {
                relative,
                absolute: path,
            });
        }
    }
    Ok(())
}

fn is_text_name(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    matches!(
        lower.rsplit('.').next(),
        Some("rs" | "ts" | "tsx" | "js" | "jsx" | "json" | "toml" | "md" | "css" | "html" | "txt")
    ) || !lower.contains('.')
}

pub(crate) fn is_definition_line(line: &str, symbol: &str) -> bool {
    let trimmed = line.trim_start();
    trimmed.contains(&format!("fn {symbol}"))
        || trimmed.contains(&format!("function {symbol}"))
        || trimmed.contains(&format!("interface {symbol}"))
        || trimmed.contains(&format!("struct {symbol}"))
        || trimmed.contains(&format!("const {symbol}"))
        || trimmed.starts_with(&format!("{symbol}:"))
}

pub(crate) fn elapsed_ms(started: Instant) -> u64 {
    u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX)
}
