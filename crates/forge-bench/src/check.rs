//! Correctness checks applied after an engine answer.

use std::path::{Component, Path, PathBuf};

use forge_paths::fence::ProcessFence;
use forge_paths::project::ProjectDirs;
use serde::{Deserialize, Serialize};

use crate::BenchError;
use crate::suite::Check;

/// The result of one correctness check.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CheckResult {
    /// Whether the check passed completely.
    pub passed: bool,
    /// Partial score from 0.0 to 1.0.
    pub score: f32,
    /// Short human-readable detail.
    pub detail: String,
}

/// Apply a task check to an answer and its repository copy.
pub fn evaluate_check(
    check: &Check,
    answer: &str,
    workdir: &Path,
) -> Result<CheckResult, BenchError> {
    match check {
        Check::Facts { facts } => {
            let found = facts
                .iter()
                .filter(|fact| answer.contains(&fact.text()))
                .count();
            let score = if facts.is_empty() {
                0.0
            } else {
                found as f32 / facts.len() as f32
            };
            Ok(CheckResult {
                passed: found == facts.len(),
                score,
                detail: format!("{found}/{} facts found", facts.len()),
            })
        }
        Check::Command { argv, cwd } => command_check(argv, cwd, workdir),
    }
}

fn command_check(argv: &[String], cwd: &Path, workdir: &Path) -> Result<CheckResult, BenchError> {
    let Some(program) = argv.first() else {
        return Err(BenchError::Suite(
            "command check has an empty argv".to_string(),
        ));
    };
    let cwd = safe_cwd(workdir, cwd)?;
    let project = ProjectDirs::open(workdir).map_err(|err| BenchError::Process(err.to_string()))?;
    let fence =
        ProcessFence::for_project(&project).map_err(|err| BenchError::Process(err.to_string()))?;
    let output = fence
        .command(program)
        .args(&argv[1..])
        .current_dir(&cwd)
        .output()
        .map_err(crate::io_error(cwd.clone()))?;
    let stderr = String::from_utf8_lossy(&output.stderr);
    let stdout = String::from_utf8_lossy(&output.stdout);
    let detail = if output.status.success() {
        "command passed".to_string()
    } else {
        let text = if stderr.trim().is_empty() {
            stdout.trim()
        } else {
            stderr.trim()
        };
        format!(
            "command exited {:?}: {}",
            output.status.code(),
            text.chars().take(300).collect::<String>()
        )
    };
    Ok(CheckResult {
        passed: output.status.success(),
        score: if output.status.success() { 1.0 } else { 0.0 },
        detail,
    })
}

fn safe_cwd(workdir: &Path, cwd: &Path) -> Result<PathBuf, BenchError> {
    if cwd.is_absolute()
        || cwd.components().any(|part| {
            matches!(
                part,
                Component::ParentDir | Component::RootDir | Component::Prefix(_)
            )
        })
    {
        return Err(BenchError::Suite(format!(
            "command cwd {} escapes the repository copy",
            cwd.display()
        )));
    }
    Ok(workdir.join(cwd))
}
