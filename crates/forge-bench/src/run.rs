//! Benchmark execution: fresh copies, prepared indexes, sequential measured runs.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

use forge_core::index::IndexKind;
use forge_index::{CancelToken, Index, NoProgress};

use crate::BenchError;
use crate::arm::Arm;
use crate::engine::{ArmCtx, BenchEngine, RepoCopy, RunOutcome};
use crate::index::{elapsed_ms, index_error, repo_root};
use crate::report::{
    BenchReport, IndexBuildRecord, ReportFiles, ReportMeta, SkippedArm, current_date, write_report,
};
use crate::stats::summarize;
use crate::suite::Suite;

/// How a benchmark run is shaped.
#[derive(Debug, Clone)]
pub struct BenchOptions {
    /// Arms to run.
    pub arms: Vec<Arm>,
    /// Repetitions per task per arm.
    pub runs: usize,
    /// Report output directory.
    pub out_dir: PathBuf,
    /// Scratch directory for repository copies.
    pub tmp_dir: PathBuf,
    /// Optional model name for report metadata.
    pub model: Option<String>,
    /// Optional effort name for report metadata.
    pub effort: Option<String>,
    /// CodeGraph version for report metadata when the arm has an installed backend.
    pub codegraph_version: Option<String>,
}

/// A completed benchmark and its report files.
#[derive(Debug)]
pub struct BenchRun {
    /// Structured report data.
    pub report: BenchReport,
    /// Written report files.
    pub files: ReportFiles,
}

/// Run a suite with explicit engine and index implementations. Injection keeps the
/// acceptance test offline while production uses the real `forge_index::Index` boundary.
pub async fn run_benchmark(
    suite_path: &Path,
    options: &BenchOptions,
    engine: Arc<dyn BenchEngine>,
    index: Arc<dyn Index>,
) -> Result<BenchRun, BenchError> {
    if options.runs == 0 {
        return Err(BenchError::Suite("--runs must be at least 1".to_string()));
    }
    if options.arms.is_empty() {
        return Err(BenchError::Suite(
            "at least one arm is required".to_string(),
        ));
    }
    let suite = Suite::load(suite_path)?;
    let suite_dir = suite_path.parent().ok_or_else(|| {
        BenchError::Suite(format!("suite path {} has no parent", suite_path.display()))
    })?;
    std::fs::create_dir_all(&options.tmp_dir).map_err(crate::io_error(options.tmp_dir.clone()))?;

    let mut outcomes: Vec<RunOutcome> = Vec::new();
    let mut skipped_arms = Vec::new();
    let mut index_builds = Vec::new();

    for arm in &options.arms {
        if *arm == Arm::CodeGraph && index.kind() == IndexKind::None {
            skipped_arms.push(SkippedArm {
                arm: arm.as_str().to_string(),
                reason: "CodeGraph not installed; skipped without downloading".to_string(),
            });
            continue;
        }
        for repo in &suite.repos {
            if repo.git.is_some() {
                return Err(BenchError::Suite(
                    "git+commit repositories are not implemented in M6; use a local path"
                        .to_string(),
                ));
            }
            let source = resolve_repo_path(suite_dir, &repo.path);
            if !source.is_dir() {
                return Err(BenchError::Suite(format!(
                    "repository {} path {} is not a directory",
                    repo.name,
                    source.display()
                )));
            }
            let base = options
                .tmp_dir
                .join(format!("base-{}-{}", slug(&repo.name), arm.as_str()));
            recreate_copy(&source, &base, true)?;

            if *arm == Arm::CodeGraph {
                let started = Instant::now();
                let root = repo_root(&base)?;
                let build = index
                    .build(&root, &NoProgress, &CancelToken::new())
                    .await
                    .map_err(index_error)?;
                index_builds.push(IndexBuildRecord {
                    repo: repo.name.clone(),
                    arm: arm.as_str().to_string(),
                    wall_ms: elapsed_ms(started),
                    files: usize::try_from(build.files).unwrap_or(usize::MAX),
                });
            }

            let tasks: Vec<_> = suite
                .tasks
                .iter()
                .filter(|task| task.repo == repo.name)
                .collect();
            for task in tasks {
                for repetition in 0..options.runs {
                    let run_root = options.tmp_dir.join(format!(
                        "run-{}-{}-{}-{repetition}",
                        slug(&repo.name),
                        arm.as_str(),
                        slug(&task.id)
                    ));
                    recreate_copy(&base, &run_root, false)?;
                    let ctx = ArmCtx {
                        arm: *arm,
                        workdir: RepoCopy::new(run_root),
                        index: (*arm == Arm::CodeGraph).then(|| index.clone()),
                        mcp: None,
                    };
                    let outcome = engine.run(task, &ctx).await?;
                    outcomes.push(outcome);
                }
            }
        }
    }

    let report = BenchReport {
        meta: ReportMeta {
            engine: engine.name(),
            model: options.model.clone(),
            effort: options.effort.clone(),
            codegraph_version: if options.arms.contains(&Arm::CodeGraph)
                && index.kind() != IndexKind::None
            {
                options.codegraph_version.clone()
            } else {
                None
            },
            runs: options.runs,
            synthetic: engine.synthetic(),
            date: current_date(),
            counting_note: "tool counts use a per-engine read classifier; fake-engine token counts are byte approximations".to_string(),
        },
        stats: summarize(&outcomes),
        runs: outcomes,
        skipped_arms,
        index_builds,
    };
    let files = write_report(&report, &options.out_dir)?;
    Ok(BenchRun { report, files })
}

fn resolve_repo_path(suite_dir: &Path, path: &Path) -> PathBuf {
    if path.is_absolute() {
        path.to_path_buf()
    } else {
        suite_dir.join(path)
    }
}

fn recreate_copy(source: &Path, dest: &Path, skip_index: bool) -> Result<(), BenchError> {
    if dest.exists() {
        std::fs::remove_dir_all(dest).map_err(crate::io_error(dest.to_path_buf()))?;
    }
    copy_dir(source, dest, skip_index)
}

fn copy_dir(source: &Path, dest: &Path, skip_index: bool) -> Result<(), BenchError> {
    std::fs::create_dir_all(dest).map_err(crate::io_error(dest.to_path_buf()))?;
    let entries = std::fs::read_dir(source).map_err(crate::io_error(source.to_path_buf()))?;
    for entry in entries {
        let entry = entry.map_err(crate::io_error(source.to_path_buf()))?;
        let name = entry.file_name();
        let skipped = if skip_index {
            matches!(
                name.to_string_lossy().as_ref(),
                ".git" | ".forge" | ".codegraph" | "target" | "node_modules"
            )
        } else {
            matches!(
                name.to_string_lossy().as_ref(),
                ".git" | ".forge" | "target" | "node_modules"
            )
        };
        if skipped {
            continue;
        }
        let from = entry.path();
        let to = dest.join(&name);
        let file_type = entry.file_type().map_err(crate::io_error(from.clone()))?;
        if file_type.is_dir() {
            copy_dir(&from, &to, skip_index)?;
        } else if file_type.is_file() {
            std::fs::copy(&from, &to).map_err(crate::io_error(to))?;
        }
    }
    Ok(())
}

fn slug(raw: &str) -> String {
    raw.chars()
        .map(|ch| {
            if ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_') {
                ch
            } else {
                '_'
            }
        })
        .collect()
}
