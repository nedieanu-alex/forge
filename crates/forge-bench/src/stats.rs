//! Pure benchmark statistics.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::arm::Arm;
use crate::engine::RunOutcome;

/// Statistics for all measured runs in one arm.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ArmStats {
    /// Arm.
    pub arm: Arm,
    /// Completed runs included. Skipped runs are excluded.
    pub runs: usize,
    /// Median input tokens.
    pub median_input_tokens: f64,
    /// Median output tokens.
    pub median_output_tokens: f64,
    /// Median wall milliseconds.
    pub median_wall_ms: f64,
    /// Minimum wall milliseconds.
    pub min_wall_ms: u64,
    /// Maximum wall milliseconds.
    pub max_wall_ms: u64,
    /// Median tool calls.
    pub median_tool_calls: f64,
    /// Median file reads.
    pub median_file_reads: f64,
    /// Median index queries.
    pub median_index_queries: f64,
    /// Passed correctness checks.
    pub checks_passed: usize,
    /// Total correctness checks.
    pub checks_total: usize,
    /// Median partial correctness score.
    pub median_score: f64,
    /// Per-category rollups.
    pub categories: BTreeMap<String, CategoryStats>,
}

/// Statistics for one task category.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CategoryStats {
    /// Completed runs.
    pub runs: usize,
    /// Median input tokens.
    pub median_input_tokens: f64,
    /// Median wall milliseconds.
    pub median_wall_ms: f64,
    /// Passed checks.
    pub checks_passed: usize,
    /// Total checks.
    pub checks_total: usize,
}

/// Arm statistics within one repository.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RepoStats {
    /// Repository name.
    pub repo: String,
    /// One entry per arm.
    pub arms: Vec<ArmStats>,
}

/// One task whose correctness outcome differs between arms.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Disagreement {
    /// Task id.
    pub task_id: String,
    /// Repository name.
    pub repo: String,
    /// Pass rate by arm name.
    pub pass_rates: BTreeMap<String, f64>,
}

/// Benchmark statistics.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Stats {
    /// Overall arm rollups.
    pub arms: Vec<ArmStats>,
    /// Per-repository arm rollups.
    pub repos: Vec<RepoStats>,
    /// Tasks where arms disagree on correctness.
    pub disagreements: Vec<Disagreement>,
}

/// Summarize measured runs. Skipped runs stay in the raw report but are not statistics.
pub fn summarize(runs: &[RunOutcome]) -> Stats {
    let measured: Vec<&RunOutcome> = runs.iter().filter(|run| !run.skipped).collect();
    let mut by_arm: BTreeMap<Arm, Vec<&RunOutcome>> = BTreeMap::new();
    for run in &measured {
        by_arm.entry(run.arm).or_default().push(*run);
    }
    let arms = by_arm
        .iter()
        .map(|(arm, group)| arm_stats(*arm, group))
        .collect::<Vec<_>>();

    let mut repo_names: Vec<String> = measured.iter().map(|run| run.repo.clone()).collect();
    repo_names.sort();
    repo_names.dedup();
    let mut repos = Vec::new();
    for repo in repo_names {
        let repo_runs: Vec<&RunOutcome> = measured
            .iter()
            .copied()
            .filter(|run| run.repo == repo)
            .collect();
        let mut repo_by_arm: BTreeMap<Arm, Vec<&RunOutcome>> = BTreeMap::new();
        for run in repo_runs {
            repo_by_arm.entry(run.arm).or_default().push(run);
        }
        repos.push(RepoStats {
            repo,
            arms: repo_by_arm
                .iter()
                .map(|(arm, group)| arm_stats(*arm, group))
                .collect(),
        });
    }

    let mut by_task: BTreeMap<(String, String), BTreeMap<Arm, (usize, usize)>> = BTreeMap::new();
    for run in &measured {
        let arms = by_task
            .entry((run.task_id.clone(), run.repo.clone()))
            .or_default();
        let entry = arms.entry(run.arm).or_default();
        entry.1 += 1;
        if run.check.passed {
            entry.0 += 1;
        }
    }
    let mut disagreements = Vec::new();
    for ((task_id, repo), arms) in by_task {
        if arms.len() < 2 {
            continue;
        }
        let mut pass_rates = BTreeMap::new();
        let mut majority_votes = Vec::new();
        for (arm, (passed, total)) in &arms {
            let rate = if *total == 0 {
                0.0
            } else {
                *passed as f64 / *total as f64
            };
            pass_rates.insert(arm.as_str().to_string(), rate);
            majority_votes.push(rate >= 0.5);
        }
        if majority_votes.iter().any(|vote| *vote) && majority_votes.iter().any(|vote| !*vote) {
            disagreements.push(Disagreement {
                task_id,
                repo,
                pass_rates,
            });
        }
    }

    Stats {
        arms,
        repos,
        disagreements,
    }
}

fn arm_stats(arm: Arm, runs: &[&RunOutcome]) -> ArmStats {
    let input: Vec<u64> = runs.iter().map(|run| run.in_tokens).collect();
    let output: Vec<u64> = runs.iter().map(|run| run.out_tokens).collect();
    let wall: Vec<u64> = runs.iter().map(|run| run.wall_ms).collect();
    let tools: Vec<u64> = runs.iter().map(|run| run.tool_calls).collect();
    let reads: Vec<u64> = runs.iter().map(|run| run.file_reads).collect();
    let queries: Vec<u64> = runs.iter().map(|run| run.index_queries).collect();
    let scores: Vec<u64> = runs
        .iter()
        .map(|run| (run.check.score * 1000.0) as u64)
        .collect();
    let checks_passed = runs.iter().filter(|run| run.check.passed).count();

    let mut category_names: Vec<String> = runs.iter().map(|run| run.category.clone()).collect();
    category_names.sort();
    category_names.dedup();
    let mut categories = BTreeMap::new();
    for category in category_names {
        let group: Vec<&&RunOutcome> = runs.iter().filter(|run| run.category == category).collect();
        let cat_input: Vec<u64> = group.iter().map(|run| run.in_tokens).collect();
        let cat_wall: Vec<u64> = group.iter().map(|run| run.wall_ms).collect();
        categories.insert(
            category,
            CategoryStats {
                runs: group.len(),
                median_input_tokens: median(&cat_input),
                median_wall_ms: median(&cat_wall),
                checks_passed: group.iter().filter(|run| run.check.passed).count(),
                checks_total: group.len(),
            },
        );
    }

    ArmStats {
        arm,
        runs: runs.len(),
        median_input_tokens: median(&input),
        median_output_tokens: median(&output),
        median_wall_ms: median(&wall),
        min_wall_ms: wall.iter().copied().min().unwrap_or(0),
        max_wall_ms: wall.iter().copied().max().unwrap_or(0),
        median_tool_calls: median(&tools),
        median_file_reads: median(&reads),
        median_index_queries: median(&queries),
        checks_passed,
        checks_total: runs.len(),
        median_score: median(&scores) / 1000.0,
        categories,
    }
}

fn median(values: &[u64]) -> f64 {
    if values.is_empty() {
        return 0.0;
    }
    let mut sorted = values.to_vec();
    sorted.sort_unstable();
    let middle = sorted.len() / 2;
    if sorted.len() % 2 == 1 {
        sorted[middle] as f64
    } else {
        (sorted[middle - 1] as f64 + sorted[middle] as f64) / 2.0
    }
}
