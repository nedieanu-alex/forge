//! Benchmark engines. The fake engine is deterministic and offline; CLI engines use the
//! same `EngineBackend` turn contract as the daemon.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;

use forge_core::engine::{EngineEvent, EngineKind, TokenUsage, TurnEnd};
use forge_core::index::ExploreQuery;
use forge_engines::backend::{
    Effort, EngineBackend, McpAttach, TimeoutPolicy, TurnMode, TurnRequest,
};
use forge_engines::cli_backend::CliBackend;
use forge_engines::detect::CliDetector;
use forge_engines::registry::CliRegistry;
use forge_index::Index;
use forge_paths::fence::ProcessFence;
use forge_paths::project::ProjectDirs;
use serde::{Deserialize, Serialize};

use crate::BenchError;
use crate::arm::Arm;
use crate::check::{CheckResult, evaluate_check};
use crate::index::{elapsed_ms, index_error, is_definition_line, repo_root, scan_files};
use crate::suite::Task;

/// A boxed future, so benchmark engines stay object safe without another dependency.
pub type BoxFuture<'a, T> = std::pin::Pin<Box<dyn std::future::Future<Output = T> + Send + 'a>>;

/// One fresh repository copy given to an engine.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RepoCopy {
    root: PathBuf,
}

impl RepoCopy {
    /// Wrap a copy root.
    pub fn new(root: PathBuf) -> Self {
        RepoCopy { root }
    }

    /// The copy root.
    pub fn root(&self) -> &std::path::Path {
        &self.root
    }
}

/// Everything one engine run needs for one arm.
pub struct ArmCtx {
    /// Index arm.
    pub arm: Arm,
    /// Fresh repository copy.
    pub workdir: RepoCopy,
    /// Index backend for the CodeGraph arm.
    pub index: Option<Arc<dyn Index>>,
    /// Per-turn index MCP attachment. S3 supplies the concrete index-only value.
    pub mcp: Option<McpAttach>,
}

/// What one engine run measured.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RunOutcome {
    /// Task id.
    pub task_id: String,
    /// Repository name.
    pub repo: String,
    /// Task category.
    pub category: String,
    /// Arm name.
    pub arm: Arm,
    /// Engine name.
    pub engine: String,
    /// Input tokens, exact for real engines that report them and approximate for fake runs.
    pub in_tokens: u64,
    /// Output tokens, exact for real engines that report them and approximate for fake runs.
    pub out_tokens: u64,
    /// Exact cost in microdollars when the engine reports one.
    pub cost_micros: Option<u64>,
    /// Tool calls started by the engine, or scripted equivalents for the fake engine.
    pub tool_calls: u64,
    /// File reads attributed to the agent.
    pub file_reads: u64,
    /// Index queries attributed to the agent.
    pub index_queries: u64,
    /// Wall time in milliseconds.
    pub wall_ms: u64,
    /// Engine retries. CLI turns do not retry in M6.
    pub retries: u64,
    /// Final answer text.
    pub answer: String,
    /// Correctness result.
    pub check: CheckResult,
    /// Whether the run was skipped instead of measured.
    pub skipped: bool,
    /// Why it was skipped.
    pub skip_reason: Option<String>,
}

/// An engine the benchmark can run.
pub trait BenchEngine: Send + Sync {
    /// Stable display name.
    fn name(&self) -> String;
    /// Whether reports must be labelled synthetic.
    fn synthetic(&self) -> bool;
    /// Run one task in one prepared arm context.
    fn run<'a>(
        &'a self,
        task: &'a Task,
        ctx: &'a ArmCtx,
    ) -> BoxFuture<'a, Result<RunOutcome, BenchError>>;
}

/// Deterministic scripted engine used by default. It does real file reads and real index
/// queries, but its token counts are approximations and its reports are synthetic.
pub struct FakeEngine;

impl BenchEngine for FakeEngine {
    fn name(&self) -> String {
        "fake".to_string()
    }

    fn synthetic(&self) -> bool {
        true
    }

    fn run<'a>(
        &'a self,
        task: &'a Task,
        ctx: &'a ArmCtx,
    ) -> BoxFuture<'a, Result<RunOutcome, BenchError>> {
        Box::pin(async move {
            let started = Instant::now();
            if !task.requires.is_empty() {
                return Ok(skipped_outcome(
                    task,
                    ctx,
                    self.name(),
                    format!("fake engine does not provide {}", task.requires.join(",")),
                    elapsed_ms(started),
                ));
            }
            let Some(symbol) = extract_symbol(&task.prompt) else {
                return Err(BenchError::Engine(format!(
                    "fake engine cannot find a symbol in the prompt for task {}",
                    task.id
                )));
            };

            let mut file_reads = 0_u64;
            let mut tool_calls = 0_u64;
            let mut index_queries = 0_u64;
            let mut input_bytes = task.prompt.len() as u64;
            let found = match ctx.arm {
                Arm::None => {
                    tool_calls += 1;
                    let scan = scan_for_symbol(ctx.workdir.root(), &symbol)?;
                    file_reads = scan.files_read;
                    tool_calls += scan.files_read;
                    input_bytes += scan.bytes_read;
                    scan.first
                }
                Arm::CodeGraph => {
                    let index = ctx.index.as_ref().ok_or(BenchError::IndexNotInstalled)?;
                    index_queries = 1;
                    tool_calls += 1;
                    let root = repo_root(ctx.workdir.root())?;
                    let query = ExploreQuery::new(symbol.clone())
                        .map_err(|err| BenchError::Index(err.to_string()))?;
                    let explored = index.explore(&root, &query).await.map_err(index_error)?;
                    let first = parse_index_match(&explored.text, &symbol);
                    if first.is_some() {
                        file_reads = 1;
                        tool_calls += 1;
                        input_bytes += 400;
                    }
                    first
                }
            };

            let answer = match found {
                Some(found) => format!(
                    "{} defines `{}` as `{}`.",
                    found.reference(),
                    symbol,
                    found.line.trim()
                ),
                None => format!("I could not find `{symbol}` in the repository."),
            };
            let out_tokens = approx_tokens(answer.len() as u64);
            let in_tokens = approx_tokens(input_bytes);
            let check = evaluate_check(&task.check, &answer, ctx.workdir.root())?;
            Ok(RunOutcome {
                task_id: task.id.clone(),
                repo: task.repo.clone(),
                category: task.category.clone(),
                arm: ctx.arm,
                engine: self.name(),
                in_tokens,
                out_tokens,
                cost_micros: None,
                tool_calls,
                file_reads,
                index_queries,
                wall_ms: elapsed_ms(started),
                retries: 0,
                answer,
                check,
                skipped: false,
                skip_reason: None,
            })
        })
    }
}

/// A real headless CLI engine. Constructing or running this type does not install anything;
/// detection only looks for an already installed CLI.
pub struct RealCliEngine {
    kind: EngineKind,
    model: Option<String>,
    effort: Option<Effort>,
}

impl RealCliEngine {
    /// Select an installed CLI engine.
    pub fn new(kind: EngineKind, model: Option<String>, effort: Option<Effort>) -> Self {
        RealCliEngine {
            kind,
            model,
            effort,
        }
    }
}

impl BenchEngine for RealCliEngine {
    fn name(&self) -> String {
        format!("{:?}", self.kind).to_ascii_lowercase()
    }

    fn synthetic(&self) -> bool {
        false
    }

    fn run<'a>(
        &'a self,
        task: &'a Task,
        ctx: &'a ArmCtx,
    ) -> BoxFuture<'a, Result<RunOutcome, BenchError>> {
        Box::pin(async move {
            let started = Instant::now();
            let project = ProjectDirs::open(ctx.workdir.root())
                .map_err(|err| BenchError::Process(err.to_string()))?;
            let fence = ProcessFence::for_project(&project)
                .map_err(|err| BenchError::Process(err.to_string()))?;
            let registry = CliRegistry::builtin();
            let spec = registry.spec(self.kind).ok_or_else(|| {
                BenchError::Engine("engine is not in the CLI registry".to_string())
            })?;
            let mut detector = CliDetector::new(fence.clone());
            let detected = detector.detect_one(spec).await.ok_or_else(|| {
                BenchError::Engine(format!(
                    "{} CLI is not installed or not probeable",
                    self.name()
                ))
            })?;
            let backend = CliBackend::new(detected, fence)
                .map_err(|err| BenchError::Engine(err.to_string()))?;
            let mode = if task.category == "fix" {
                TurnMode::Build
            } else {
                TurnMode::ReadOnly
            };
            let prompt = format!(
                "{}\n\nWork in the current repository copy. Answer concisely and include exact file:line references when the task asks for them.",
                task.prompt
            );
            let request = TurnRequest {
                prompt,
                model: self.model.clone(),
                resume: None,
                mode,
                effort: self.effort,
                timeouts: TimeoutPolicy::default(),
                mcp: ctx.mcp.clone(),
            };
            let mut turn = backend
                .start_turn(request)
                .await
                .map_err(|err| BenchError::Engine(err.to_string()))?;

            let mut tool_calls = 0_u64;
            let mut file_reads = 0_u64;
            let mut index_queries = 0_u64;
            let mut usage = TokenUsage::default();
            let mut final_text: Option<String> = None;
            let mut deltas = String::new();
            loop {
                let Some(event) = turn.next_event().await else {
                    return Err(BenchError::Engine(
                        "engine stream ended before its terminal event".to_string(),
                    ));
                };
                match event {
                    EngineEvent::TextDelta { text } => deltas.push_str(&text),
                    EngineEvent::TextFinal { text } => final_text = Some(text),
                    EngineEvent::ToolCallStarted {
                        name,
                        input_summary,
                        ..
                    } => {
                        tool_calls += 1;
                        if name.contains("codegraph_explore") {
                            index_queries += 1;
                        }
                        if classifies_as_file_read(self.kind, &name, input_summary.as_str()) {
                            file_reads += 1;
                        }
                    }
                    EngineEvent::Usage { usage: next } => usage = next,
                    EngineEvent::Exited { outcome } => {
                        let end = turn
                            .wait()
                            .await
                            .map_err(|err| BenchError::Engine(err.to_string()))?;
                        let end_completed = matches!(&end, TurnEnd::Completed { .. });
                        let event_completed = matches!(&outcome, TurnEnd::Completed { .. });
                        if !end_completed || !event_completed {
                            return Err(BenchError::Engine(format!(
                                "engine turn did not complete: {end:?}"
                            )));
                        }
                        break;
                    }
                    _ => {}
                }
            }

            let answer = final_text.unwrap_or(deltas);
            let check = evaluate_check(&task.check, &answer, ctx.workdir.root())?;
            Ok(RunOutcome {
                task_id: task.id.clone(),
                repo: task.repo.clone(),
                category: task.category.clone(),
                arm: ctx.arm,
                engine: self.name(),
                in_tokens: usage.input_tokens.unwrap_or(0),
                out_tokens: usage.output_tokens.unwrap_or(0),
                cost_micros: usage.cost_usd_micros,
                tool_calls,
                file_reads,
                index_queries,
                wall_ms: elapsed_ms(started),
                retries: 0,
                answer,
                check,
                skipped: false,
                skip_reason: None,
            })
        })
    }
}

struct SymbolScan {
    first: Option<SymbolMatch>,
    files_read: u64,
    bytes_read: u64,
}

struct SymbolMatch {
    path: String,
    line_number: u32,
    line: String,
}

impl SymbolMatch {
    fn reference(&self) -> String {
        format!("{}:{}", self.path, self.line_number)
    }
}

fn scan_for_symbol(root: &std::path::Path, symbol: &str) -> Result<SymbolScan, BenchError> {
    let mut files_read = 0_u64;
    let mut bytes_read = 0_u64;
    let mut fallback = None;
    for file in scan_files(root)? {
        let text = std::fs::read_to_string(&file.absolute)
            .map_err(crate::io_error(file.absolute.clone()))?;
        files_read += 1;
        bytes_read += text.len() as u64;
        for (index, line) in text.lines().enumerate() {
            if !line.contains(symbol) {
                continue;
            }
            let found = SymbolMatch {
                path: file.relative.clone(),
                line_number: u32::try_from(index + 1).unwrap_or(u32::MAX),
                line: line.to_string(),
            };
            if is_definition_line(line, symbol) {
                return Ok(SymbolScan {
                    first: Some(found),
                    files_read,
                    bytes_read,
                });
            }
            if fallback.is_none() {
                fallback = Some(found);
            }
        }
    }
    Ok(SymbolScan {
        first: fallback,
        files_read,
        bytes_read,
    })
}

fn parse_index_match(text: &str, symbol: &str) -> Option<SymbolMatch> {
    let mut fallback = None;
    for line in text.lines() {
        let Some(found) = parse_index_line(line) else {
            continue;
        };
        if is_definition_line(&found.line, symbol) {
            return Some(found);
        }
        if fallback.is_none() {
            fallback = Some(found);
        }
    }
    fallback
}

fn parse_index_line(line: &str) -> Option<SymbolMatch> {
    let mut parts = line.splitn(3, ':');
    let path = parts.next()?.replace('\\', "/");
    let line_number = parts.next()?.parse::<u32>().ok()?;
    let text = parts.next().unwrap_or("").trim().to_string();
    if path.is_empty() {
        return None;
    }
    Some(SymbolMatch {
        path,
        line_number,
        line: text,
    })
}

fn extract_symbol(prompt: &str) -> Option<String> {
    const STOP: &[&str] = &[
        "find",
        "the",
        "definition",
        "of",
        "and",
        "answer",
        "with",
        "file",
        "line",
        "make",
        "tests",
        "pass",
    ];
    prompt
        .split(|ch: char| !(ch.is_ascii_alphanumeric() || ch == '_'))
        .rfind(|part| part.len() >= 3 && !STOP.contains(&part.to_ascii_lowercase().as_str()))
        .map(str::to_string)
}

fn approx_tokens(bytes: u64) -> u64 {
    bytes.div_ceil(4)
}

fn skipped_outcome(
    task: &Task,
    ctx: &ArmCtx,
    engine: String,
    reason: String,
    wall_ms: u64,
) -> RunOutcome {
    RunOutcome {
        task_id: task.id.clone(),
        repo: task.repo.clone(),
        category: task.category.clone(),
        arm: ctx.arm,
        engine,
        in_tokens: 0,
        out_tokens: 0,
        cost_micros: None,
        tool_calls: 0,
        file_reads: 0,
        index_queries: 0,
        wall_ms,
        retries: 0,
        answer: String::new(),
        check: CheckResult {
            passed: false,
            score: 0.0,
            detail: "skipped".to_string(),
        },
        skipped: true,
        skip_reason: Some(reason),
    }
}

fn classifies_as_file_read(kind: EngineKind, name: &str, input_summary: &str) -> bool {
    match kind {
        EngineKind::Claude => matches!(name, "Read" | "Grep" | "Glob"),
        EngineKind::Codex | EngineKind::Opencode | EngineKind::CursorAgent => {
            let lower = name.to_ascii_lowercase();
            if lower.contains("read") || lower.contains("grep") || lower.contains("glob") {
                return true;
            }
            if !(lower.contains("shell") || lower.contains("exec") || lower.contains("bash")) {
                return false;
            }
            ["cat ", "sed -n", "head ", "rg ", "grep "]
                .iter()
                .any(|prefix| input_summary.trim_start().starts_with(prefix))
        }
        EngineKind::AnthropicApi | EngineKind::OpenAiApi | EngineKind::Ollama => false,
    }
}
