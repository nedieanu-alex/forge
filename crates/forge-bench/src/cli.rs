//! Command line of the `forge-bench` binary.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use clap::{Parser, Subcommand, ValueEnum};
use forge_core::engine::EngineKind;
use forge_engines::backend::Effort;
use forge_index::{CodeGraph, Index, NoIndex};
use forge_paths::DataDir;
use forge_paths::fence::ProcessFence;

use crate::BenchError;
use crate::arm::Arm;
use crate::engine::{BenchEngine, FakeEngine, RealCliEngine};
use crate::index::resolve_codegraph_install;
use crate::run::{BenchOptions, run_benchmark};
use crate::suite::Suite;

/// forge-bench: measure coding agents with and without a code index.
#[derive(Debug, Parser)]
#[command(name = "forge-bench", version, about)]
pub struct Cli {
    /// Command to run.
    #[command(subcommand)]
    pub command: BenchCommand,
}

/// Benchmark subcommands.
#[derive(Debug, Subcommand)]
pub enum BenchCommand {
    /// Run a benchmark suite.
    Run(Box<RunArgs>),
    /// List repositories and tasks in a suite.
    List {
        /// Suite TOML file.
        #[arg(long, value_name = "FILE")]
        suite: PathBuf,
    },
}

/// Arguments for `forge-bench run`.
#[derive(Debug, clap::Args)]
pub struct RunArgs {
    /// Suite TOML file.
    #[arg(long, value_name = "FILE")]
    pub suite: PathBuf,
    /// Run one arm. Without this or `--arms`, both none and codegraph run.
    #[arg(long, value_enum)]
    pub index: Option<IndexArg>,
    /// Comma-separated arms, for example `none,codegraph`.
    #[arg(long, value_name = "none,codegraph", conflicts_with = "index")]
    pub arms: Option<String>,
    /// Engine to measure. `fake` is the default and never spends tokens.
    #[arg(long, value_enum, default_value_t = EngineArg::Fake)]
    pub engine: EngineArg,
    /// Repetitions per task per arm.
    #[arg(long, default_value_t = 3)]
    pub runs: usize,
    /// Report output directory.
    #[arg(long, value_name = "DIR")]
    pub out: Option<PathBuf>,
    /// Scratch directory for repository copies.
    #[arg(long, value_name = "DIR")]
    pub tmp: Option<PathBuf>,
    /// Forge data folder used to derive default output and scratch folders.
    #[arg(long, value_name = "DIR")]
    pub data_dir: Option<PathBuf>,
    /// Already installed CodeGraph binary. The harness never downloads it.
    #[arg(long, value_name = "PATH")]
    pub codegraph_bin: Option<PathBuf>,
    /// Confirm that a real engine may spend tokens.
    #[arg(long)]
    pub yes: bool,
    /// Model override passed to a real engine.
    #[arg(long, value_name = "MODEL")]
    pub model: Option<String>,
    /// Effort override passed to a real engine: low, medium, high, xhigh or max.
    #[arg(long, value_name = "LEVEL", value_parser = parse_effort_name)]
    pub effort: Option<String>,
}

/// Index arm CLI value.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum IndexArg {
    /// No index.
    None,
    /// CodeGraph.
    Codegraph,
}

impl IndexArg {
    fn arm(self) -> Arm {
        match self {
            IndexArg::None => Arm::None,
            IndexArg::Codegraph => Arm::CodeGraph,
        }
    }
}

/// Engine CLI value.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum EngineArg {
    /// Deterministic offline engine.
    Fake,
    /// Claude Code CLI.
    Claude,
    /// OpenAI Codex CLI.
    Codex,
    /// OpenCode CLI.
    Opencode,
}

/// Engine selection after CLI parsing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EngineChoice {
    /// Fake engine.
    Fake,
    /// Real CLI engine kind.
    Real(EngineKind),
}

impl EngineArg {
    /// Convert the CLI value.
    pub fn choice(self) -> EngineChoice {
        match self {
            EngineArg::Fake => EngineChoice::Fake,
            EngineArg::Claude => EngineChoice::Real(EngineKind::Claude),
            EngineArg::Codex => EngineChoice::Real(EngineKind::Codex),
            EngineArg::Opencode => EngineChoice::Real(EngineKind::Opencode),
        }
    }
}

/// Execute the parsed CLI.
pub async fn execute(cli: Cli) -> Result<(), BenchError> {
    match cli.command {
        BenchCommand::List { suite } => {
            let suite = Suite::load(&suite)?;
            println!("repositories:");
            for repo in &suite.repos {
                println!("  {} ({})", repo.name, repo.path.display());
            }
            println!("tasks:");
            for task in &suite.tasks {
                println!("  {} [{}] {}", task.id, task.category, task.repo);
            }
            Ok(())
        }
        BenchCommand::Run(args) => run(*args).await,
    }
}

async fn run(args: RunArgs) -> Result<(), BenchError> {
    let suite = Suite::load(&args.suite)?;
    let arms = resolve_arms(args.index, args.arms.as_deref())?;
    let choice = args.engine.choice();
    ensure_real_engine_allowed(choice, args.yes, args.runs, arms.len(), suite.tasks.len())?;
    if let Some(warning) = cost_warning(choice, args.runs, arms.len(), suite.tasks.len()) {
        println!("{warning}");
    }

    let data_dir = resolve_data_dir(args.data_dir.as_deref())?;
    let base = default_base_dir(data_dir.as_ref().map(DataDir::root))?;
    let out_dir = args.out.unwrap_or_else(|| base.join("reports"));
    let tmp_dir = args.tmp.unwrap_or_else(|| base.join("work"));
    let mut options = BenchOptions {
        arms,
        runs: args.runs,
        out_dir,
        tmp_dir,
        model: args.model.clone(),
        effort: args.effort.clone(),
        codegraph_version: None,
    };
    let engine: Arc<dyn BenchEngine> = match choice {
        EngineChoice::Fake => Arc::new(FakeEngine),
        EngineChoice::Real(kind) => Arc::new(RealCliEngine::new(
            kind,
            args.model,
            args.effort.as_deref().and_then(parse_effort),
        )),
    };
    let resolved = if options.arms.contains(&Arm::CodeGraph) {
        resolve_codegraph_install(data_dir.as_ref(), args.codegraph_bin.as_deref())?
    } else {
        None
    };
    if let Some(resolved) = &resolved {
        options.codegraph_version = Some(resolved.version.clone());
    }
    let index: Arc<dyn Index> = match resolved {
        Some(resolved) => {
            let fence_data = DataDir::from_flag(&options.tmp_dir)
                .map_err(|err| BenchError::Paths(err.to_string()))?;
            let fence = ProcessFence::for_data(&fence_data)
                .map_err(|err| BenchError::Paths(err.to_string()))?;
            Arc::new(CodeGraph::new(resolved.binary, fence))
        }
        None => Arc::new(NoIndex),
    };
    let result = run_benchmark(&args.suite, &options, engine, index).await?;
    println!("wrote {}", result.files.markdown.display());
    println!("wrote {}", result.files.json.display());
    for skipped in &result.report.skipped_arms {
        println!("{}: {}", skipped.arm, skipped.reason);
    }
    Ok(())
}

/// Resolve `--index` or `--arms` into the arm list.
pub fn resolve_arms(index: Option<IndexArg>, arms: Option<&str>) -> Result<Vec<Arm>, BenchError> {
    if let Some(index) = index {
        return Ok(vec![index.arm()]);
    }
    let Some(raw) = arms else {
        return Ok(vec![Arm::None, Arm::CodeGraph]);
    };
    let mut out = Vec::new();
    for part in raw.split(',') {
        let arm = Arm::parse(part.trim())?;
        if !out.contains(&arm) {
            out.push(arm);
        }
    }
    if out.is_empty() {
        return Err(BenchError::Suite("--arms must not be empty".to_string()));
    }
    Ok(out)
}

/// Refuse real engines without explicit confirmation.
pub fn ensure_real_engine_allowed(
    choice: EngineChoice,
    yes: bool,
    runs: usize,
    arms: usize,
    tasks: usize,
) -> Result<(), BenchError> {
    if matches!(choice, EngineChoice::Fake) || yes {
        return Ok(());
    }
    let warning = cost_warning(choice, runs, arms, tasks)
        .unwrap_or_else(|| "real engine run, est. cost unknown".to_string());
    Err(BenchError::Engine(format!(
        "{warning}; pass --yes to allow token spend"
    )))
}

/// The cost warning printed before a real run.
pub fn cost_warning(
    choice: EngineChoice,
    runs: usize,
    arms: usize,
    tasks: usize,
) -> Option<String> {
    if matches!(choice, EngineChoice::Fake) {
        None
    } else {
        Some(format!(
            "{runs} runs × {arms} arms × {tasks} tasks, est. cost unknown"
        ))
    }
}

fn parse_effort_name(raw: &str) -> Result<String, String> {
    match raw.to_ascii_lowercase().as_str() {
        "low" | "medium" | "high" | "xhigh" | "max" => Ok(raw.to_ascii_lowercase()),
        _ => Err("effort must be low, medium, high, xhigh or max".to_string()),
    }
}

fn parse_effort(raw: &str) -> Option<Effort> {
    match raw.to_ascii_lowercase().as_str() {
        "low" => Some(Effort::Low),
        "medium" => Some(Effort::Medium),
        "high" => Some(Effort::High),
        "xhigh" => Some(Effort::XHigh),
        "max" => Some(Effort::Max),
        _ => None,
    }
}

fn resolve_data_dir(flag: Option<&Path>) -> Result<Option<DataDir>, BenchError> {
    if let Some(flag) = flag {
        return DataDir::from_flag(flag)
            .map(Some)
            .map_err(|err| BenchError::Paths(err.to_string()));
    }
    let exe_dir =
        forge_paths::resolve::exe_dir().map_err(|err| BenchError::Paths(err.to_string()))?;
    let Some(record) = forge_paths::resolve::read_pointer_record(&exe_dir)
        .map_err(|err| BenchError::Paths(err.to_string()))?
    else {
        return Ok(None);
    };
    if !record.path.is_dir()
        || (!record.c_confirmed && forge_paths::resolve::is_on_system_drive(&record.path))
    {
        return Ok(None);
    }
    DataDir::from_flag(&record.path)
        .map(Some)
        .map_err(|err| BenchError::Paths(err.to_string()))
}

fn default_base_dir(data_dir: Option<&Path>) -> Result<PathBuf, BenchError> {
    if let Some(data_dir) = data_dir {
        return Ok(data_dir.join("bench"));
    }
    #[cfg(windows)]
    {
        let forge = Path::new(r"G:\Forge");
        if forge.is_dir() {
            return Ok(forge.join(".tmp").join("forge-bench"));
        }
    }
    let cwd = std::env::current_dir().map_err(|source| BenchError::Io {
        path: PathBuf::from("."),
        source,
    })?;
    Ok(cwd.join(".tmp").join("forge-bench"))
}
