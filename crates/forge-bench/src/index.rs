//! The benchmark's small index adapter. It mirrors the planned `Index` contract closely
//! enough that the forge-index backend can replace the CLI adapter without changing the harness.

use std::path::{Path, PathBuf};
use std::time::Instant;

use forge_paths::fence::ProcessFence;
use forge_paths::project::ProjectDirs;

use crate::BenchError;

/// Cost of preparing an index for one repository copy.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IndexBuild {
    /// Wall time in milliseconds.
    pub wall_ms: u64,
    /// Files represented in the index.
    pub files: usize,
}

/// The index operations the benchmark needs.
pub trait BenchIndex: Send + Sync {
    /// Stable backend name.
    fn name(&self) -> &'static str;
    /// Whether the backend is installed locally. The harness never installs it.
    fn installed(&self) -> bool;
    /// Build or refresh the index inside one repository copy.
    fn build(&self, root: &Path) -> Result<IndexBuild, BenchError>;
    /// Answer one lexical or semantic query.
    fn explore(&self, root: &Path, query: &str) -> Result<String, BenchError>;
}

/// No index. Used for the `none` arm.
pub struct NoIndex;

impl BenchIndex for NoIndex {
    fn name(&self) -> &'static str {
        "none"
    }

    fn installed(&self) -> bool {
        true
    }

    fn build(&self, _root: &Path) -> Result<IndexBuild, BenchError> {
        Ok(IndexBuild {
            wall_ms: 0,
            files: 0,
        })
    }

    fn explore(&self, _root: &Path, _query: &str) -> Result<String, BenchError> {
        Err(BenchError::IndexNotInstalled)
    }
}

/// Deterministic lexical index used by offline tests. It reads real files when building
/// the index and stores a marker inside `.codegraph` so arm setup is observable.
pub struct FakeIndex;

impl BenchIndex for FakeIndex {
    fn name(&self) -> &'static str {
        "fake"
    }

    fn installed(&self) -> bool {
        true
    }

    fn build(&self, root: &Path) -> Result<IndexBuild, BenchError> {
        let started = Instant::now();
        let files = scan_files(root)?;
        let index_dir = root.join(".codegraph");
        std::fs::create_dir_all(&index_dir).map_err(crate::io_error(index_dir.clone()))?;
        let marker = index_dir.join("fake-index.json");
        let body = serde_json::json!({
            "backend": "fake",
            "files": files.len(),
        });
        std::fs::write(
            &marker,
            serde_json::to_vec_pretty(&body).map_err(BenchError::Json)?,
        )
        .map_err(crate::io_error(marker))?;
        Ok(IndexBuild {
            wall_ms: elapsed_ms(started),
            files: files.len(),
        })
    }

    fn explore(&self, root: &Path, query: &str) -> Result<String, BenchError> {
        lexical_matches(root, query)
    }
}

/// CodeGraph installed on the machine. This adapter is intentionally small; the
/// forge-index backend becomes the implementation behind it when S1 lands.
pub struct CodeGraphCliIndex {
    bin: Option<PathBuf>,
}

impl CodeGraphCliIndex {
    /// Use an explicit binary path, or the conventional name resolved by the process fence.
    pub fn new(bin: Option<PathBuf>) -> Self {
        CodeGraphCliIndex { bin }
    }

    fn program(&self) -> Option<PathBuf> {
        match &self.bin {
            Some(path) if path.is_file() => Some(path.clone()),
            Some(_) => None,
            None => which_codegraph(),
        }
    }
}

impl BenchIndex for CodeGraphCliIndex {
    fn name(&self) -> &'static str {
        "codegraph"
    }

    fn installed(&self) -> bool {
        self.program().is_some()
    }

    fn build(&self, root: &Path) -> Result<IndexBuild, BenchError> {
        let Some(program) = self.program() else {
            return Err(BenchError::IndexNotInstalled);
        };
        let started = Instant::now();
        let output = codegraph_command(root, &program)?
            .arg("init")
            .output()
            .map_err(crate::io_error(program.clone()))?;
        if !output.status.success() {
            return Err(BenchError::Index(format!(
                "codegraph init failed: {}",
                String::from_utf8_lossy(&output.stderr).trim()
            )));
        }
        Ok(IndexBuild {
            wall_ms: elapsed_ms(started),
            files: 0,
        })
    }

    fn explore(&self, root: &Path, query: &str) -> Result<String, BenchError> {
        let Some(program) = self.program() else {
            return Err(BenchError::IndexNotInstalled);
        };
        let output = codegraph_command(root, &program)?
            .arg("explore")
            .arg(query)
            .arg("--json")
            .output()
            .map_err(crate::io_error(program.clone()))?;
        if !output.status.success() {
            return Err(BenchError::Index(format!(
                "codegraph explore failed: {}",
                String::from_utf8_lossy(&output.stderr).trim()
            )));
        }
        Ok(String::from_utf8_lossy(&output.stdout).into_owned())
    }
}

fn codegraph_command(root: &Path, program: &Path) -> Result<std::process::Command, BenchError> {
    let project = ProjectDirs::open(root).map_err(|err| BenchError::Process(err.to_string()))?;
    let fence =
        ProcessFence::for_project(&project).map_err(|err| BenchError::Process(err.to_string()))?;
    let mut command = fence.command(program);
    command.env("CODEGRAPH_TELEMETRY", "0");
    command.env("DO_NOT_TRACK", "1");
    Ok(command)
}

fn which_codegraph() -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    let names: &[&str] = if cfg!(windows) {
        &["codegraph.exe", "codegraph.cmd", "codegraph"]
    } else {
        &["codegraph"]
    };
    std::env::split_paths(&path)
        .flat_map(|dir| names.iter().map(move |name| dir.join(name)))
        .find(|candidate| candidate.is_file())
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

pub(crate) fn lexical_matches(root: &Path, query: &str) -> Result<String, BenchError> {
    let needle = query.to_ascii_lowercase();
    let mut definitions = Vec::new();
    let mut fallback = Vec::new();
    for file in scan_files(root)? {
        let text = std::fs::read_to_string(&file.absolute)
            .map_err(crate::io_error(file.absolute.clone()))?;
        for (index, line) in text.lines().enumerate() {
            if line.to_ascii_lowercase().contains(&needle) {
                let rendered = format!("{}:{}: {}", file.relative, index + 1, line.trim());
                if is_definition_line(line, query) {
                    definitions.push(rendered);
                } else {
                    fallback.push(rendered);
                }
            }
        }
    }
    definitions.extend(fallback);
    definitions.truncate(5);
    Ok(definitions.join("\n"))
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
