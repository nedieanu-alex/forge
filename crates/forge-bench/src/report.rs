//! Markdown and JSON benchmark reports.

use std::path::{Path, PathBuf};

use forge_core::now_ms;
use serde::{Deserialize, Serialize};

use crate::BenchError;
use crate::engine::RunOutcome;
use crate::stats::Stats;

/// Report metadata.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ReportMeta {
    /// Engine display name.
    pub engine: String,
    /// Model when one was selected.
    pub model: Option<String>,
    /// Effort when one was selected.
    pub effort: Option<String>,
    /// CodeGraph version when known.
    pub codegraph_version: Option<String>,
    /// Requested repetitions per task per arm.
    pub runs: usize,
    /// Whether the run used the deterministic fake engine.
    pub synthetic: bool,
    /// Report date, UTC `yyyy-mm-dd`.
    pub date: String,
    /// Counts from CLI events are classified with an engine-specific approximation table.
    pub counting_note: String,
}

/// An arm that did not run.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkippedArm {
    /// Arm name.
    pub arm: String,
    /// Human-readable reason.
    pub reason: String,
}

/// Index preparation cost for one repository and arm.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IndexBuildRecord {
    /// Repository name.
    pub repo: String,
    /// Arm name.
    pub arm: String,
    /// Total build milliseconds across prepared copies in this harness revision.
    pub wall_ms: u64,
    /// Files represented in the index.
    pub files: usize,
}

/// The complete raw report.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BenchReport {
    /// Metadata.
    pub meta: ReportMeta,
    /// Pure statistics.
    pub stats: Stats,
    /// Raw run outcomes.
    pub runs: Vec<RunOutcome>,
    /// Arms not run.
    pub skipped_arms: Vec<SkippedArm>,
    /// Index build cost, reported separately from agent time.
    pub index_builds: Vec<IndexBuildRecord>,
}

/// Files written for one report.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReportFiles {
    /// Markdown report.
    pub markdown: PathBuf,
    /// Raw JSON report.
    pub json: PathBuf,
}

/// Write Markdown and JSON reports into `out_dir`.
pub fn write_report(report: &BenchReport, out_dir: &Path) -> Result<ReportFiles, BenchError> {
    std::fs::create_dir_all(out_dir).map_err(crate::io_error(out_dir.to_path_buf()))?;
    let markdown = out_dir.join(format!("{}.md", report.meta.date));
    let json = out_dir.join(format!("{}.json", report.meta.date));
    std::fs::write(&markdown, render_markdown(report))
        .map_err(crate::io_error(markdown.clone()))?;
    let json_text = serde_json::to_string_pretty(report).map_err(BenchError::Json)?;
    std::fs::write(&json, json_text).map_err(crate::io_error(json.clone()))?;
    Ok(ReportFiles { markdown, json })
}

/// Render the human report.
pub fn render_markdown(report: &BenchReport) -> String {
    let mut out = String::new();
    out.push_str("# Code-index benchmark report\n\n");
    if report.meta.synthetic {
        out.push_str("**SYNTHETIC (fake engine, proves the harness, not CodeGraph).**\n\n");
    } else {
        out.push_str(
            "Real engine run. Token and cost fields are engine-reported when present.\n\n",
        );
    }
    out.push_str(&format!("- Engine: {}\n", report.meta.engine));
    if let Some(model) = &report.meta.model {
        out.push_str(&format!("- Model: {model}\n"));
    }
    if let Some(effort) = &report.meta.effort {
        out.push_str(&format!("- Effort: {effort}\n"));
    }
    if let Some(version) = &report.meta.codegraph_version {
        out.push_str(&format!("- CodeGraph: {version}\n"));
    }
    out.push_str(&format!("- Runs per task per arm: {}\n", report.meta.runs));
    out.push_str(&format!("- Counting: {}\n\n", report.meta.counting_note));

    if !report.skipped_arms.is_empty() {
        out.push_str("## Skipped arms\n\n");
        for skipped in &report.skipped_arms {
            out.push_str(&format!("- {}: {}\n", skipped.arm, skipped.reason));
        }
        out.push('\n');
    }

    out.push_str("## Overall medians\n\n");
    out.push_str("| arm | runs | input tokens | output tokens | wall ms | tool calls | file reads | index queries | correctness |\n");
    out.push_str("| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | --- |\n");
    for arm in &report.stats.arms {
        out.push_str(&format!(
            "| {} | {} | {:.1} | {:.1} | {:.1} | {:.1} | {:.1} | {:.1} | {}/{} |\n",
            arm.arm.as_str(),
            arm.runs,
            arm.median_input_tokens,
            arm.median_output_tokens,
            arm.median_wall_ms,
            arm.median_tool_calls,
            arm.median_file_reads,
            arm.median_index_queries,
            arm.checks_passed,
            arm.checks_total,
        ));
    }
    out.push('\n');

    out.push_str("## Repositories\n\n");
    for repo in &report.stats.repos {
        out.push_str(&format!("### {}\n\n", repo.repo));
        out.push_str("| arm | runs | input tokens | wall ms | correctness |\n");
        out.push_str("| --- | ---: | ---: | ---: | --- |\n");
        for arm in &repo.arms {
            out.push_str(&format!(
                "| {} | {} | {:.1} | {:.1} | {}/{} |\n",
                arm.arm.as_str(),
                arm.runs,
                arm.median_input_tokens,
                arm.median_wall_ms,
                arm.checks_passed,
                arm.checks_total,
            ));
        }
        out.push('\n');
    }

    if !report.index_builds.is_empty() {
        out.push_str("## Index build time\n\n");
        out.push_str("Index preparation is reported separately. Agent wall time measures queries and reads, not indexing.\n\n");
        out.push_str("| repo | arm | wall ms | files |\n");
        out.push_str("| --- | --- | ---: | ---: |\n");
        for build in &report.index_builds {
            out.push_str(&format!(
                "| {} | {} | {} | {} |\n",
                build.repo, build.arm, build.wall_ms, build.files
            ));
        }
        out.push('\n');
    }

    out.push_str("## Correctness disagreements\n\n");
    if report.stats.disagreements.is_empty() {
        out.push_str("No correctness disagreements between arms.\n");
    } else {
        for disagreement in &report.stats.disagreements {
            let rates = disagreement
                .pass_rates
                .iter()
                .map(|(arm, rate)| format!("{arm} {:.0}%", rate * 100.0))
                .collect::<Vec<_>>()
                .join(", ");
            out.push_str(&format!(
                "- `{}` in `{}`: {}\n",
                disagreement.task_id, disagreement.repo, rates
            ));
        }
    }
    out
}

/// Current UTC date as `yyyy-mm-dd`.
pub fn current_date() -> String {
    let days = now_ms().div_euclid(86_400_000);
    let (year, month, day) = civil_from_days(days);
    format!("{year:04}-{month:02}-{day:02}")
}

fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let year = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = mp + if mp < 10 { 3 } else { -9 };
    let year = year + i64::from(month <= 2);
    (
        year,
        u32::try_from(month).unwrap_or(1),
        u32::try_from(day).unwrap_or(1),
    )
}
