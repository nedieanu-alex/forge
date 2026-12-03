#![allow(clippy::expect_used)]

use std::path::{Path, PathBuf};
use std::sync::Arc;

use forge_bench::arm::Arm;
use forge_bench::check::evaluate_check;
use forge_bench::cli::{EngineChoice, cost_warning, ensure_real_engine_allowed};
use forge_bench::engine::FakeEngine;
use forge_bench::index::resolve_codegraph_install;
use forge_bench::run::{BenchOptions, run_benchmark};
use forge_bench::suite::{Check, FileLine};
use forge_core::engine::EngineKind;
use forge_core::index::{ExploreTool, Explored, IndexError, IndexKind, RepoRoot};
use forge_index::pins::CODEGRAPH_VERSION;
use forge_index::{
    BoxFuture, BuildStats, CancelToken, DiskState, FakeIndex, Index, NoIndex, Progress, SyncStats,
};
use forge_paths::DataDir;
use forge_paths::install_map::{InstallMap, InstalledBy, NewInstall};

fn workspace_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn scratch(name: &str) -> PathBuf {
    let root = workspace_root()
        .join(".tmp")
        .join("forge-bench-tests")
        .join(name);
    if root.exists() {
        std::fs::remove_dir_all(&root).expect("remove old scratch");
    }
    std::fs::create_dir_all(&root).expect("create scratch");
    root
}

fn options(root: &Path, runs: usize, arms: Vec<Arm>) -> BenchOptions {
    BenchOptions {
        arms,
        runs,
        out_dir: root.join("reports"),
        tmp_dir: root.join("work"),
        model: None,
        effort: None,
        codegraph_version: None,
    }
}

fn write_mini_suite(root: &Path) -> PathBuf {
    let fixture = workspace_root()
        .join("bench/fixtures/ts-blog")
        .to_string_lossy()
        .replace('\\', "/");
    let text = format!(
        "[[repos]]\nname = \"ts-blog\"\npath = \"{fixture}\"\n\n[[tasks]]\nid = \"ts-render-list\"\nrepo = \"ts-blog\"\ncategory = \"question\"\nprompt = \"Find the definition of renderPostList and answer with file:line.\"\nrequires = []\ncheck_facts = [\"src/render.ts:3\"]\n"
    );
    let path = root.join("mini.toml");
    std::fs::write(&path, text).expect("write mini suite");
    path
}

/// The real fake backend is intentionally memory-only. The harness test adds a small disk
/// marker so the prebuilt-index copy contract remains directly observable.
#[derive(Default)]
struct MarkerFakeIndex {
    inner: FakeIndex,
}

impl Index for MarkerFakeIndex {
    fn kind(&self) -> IndexKind {
        self.inner.kind()
    }

    fn explore_tool(&self) -> ExploreTool {
        self.inner.explore_tool()
    }

    fn status<'a>(&'a self, root: &'a RepoRoot) -> BoxFuture<'a, Result<DiskState, IndexError>> {
        self.inner.status(root)
    }

    fn build<'a>(
        &'a self,
        root: &'a RepoRoot,
        progress: &'a dyn Progress,
        cancel: &'a CancelToken,
    ) -> BoxFuture<'a, Result<BuildStats, IndexError>> {
        Box::pin(async move {
            let stats = self.inner.build(root, progress, cancel).await?;
            let index_dir = root.path().join(".codegraph");
            std::fs::create_dir_all(&index_dir).map_err(|err| IndexError::io(&index_dir, &err))?;
            let marker = index_dir.join("fake-index.json");
            let body = format!(
                "{{\"backend\":\"fake\",\"files\":{},\"symbols\":{}}}\n",
                stats.files, stats.symbols
            );
            std::fs::write(&marker, body).map_err(|err| IndexError::io(&marker, &err))?;
            Ok(stats)
        })
    }

    fn sync<'a>(
        &'a self,
        root: &'a RepoRoot,
        cancel: &'a CancelToken,
    ) -> BoxFuture<'a, Result<SyncStats, IndexError>> {
        self.inner.sync(root, cancel)
    }

    fn explore<'a>(
        &'a self,
        root: &'a RepoRoot,
        query: &'a forge_core::index::ExploreQuery,
    ) -> BoxFuture<'a, Result<Explored, IndexError>> {
        self.inner.explore(root, query)
    }
}

fn fake_index() -> Arc<dyn Index> {
    Arc::new(MarkerFakeIndex::default())
}

#[tokio::test]
async fn bench_none_vs_codegraph_on_two_repos_writes_report() {
    let root = scratch("two-repos");
    let suite = workspace_root().join("bench/suites/m6.toml");
    let result = run_benchmark(
        &suite,
        &options(&root, 3, vec![Arm::None, Arm::CodeGraph]),
        Arc::new(FakeEngine),
        fake_index(),
    )
    .await
    .expect("benchmark");

    assert!(result.files.markdown.is_file());
    assert!(result.files.json.is_file());
    assert_eq!(result.report.runs.len(), 13 * 2 * 3);
    assert_eq!(result.report.stats.arms.len(), 2);
    assert_eq!(result.report.index_builds.len(), 2);
    assert!(result.report.stats.disagreements.is_empty());
    let measured: Vec<_> = result
        .report
        .runs
        .iter()
        .filter(|run| !run.skipped)
        .collect();
    assert_eq!(measured.len(), 12 * 2 * 3);
    assert!(measured.iter().all(|run| run.check.passed));
    assert!(
        result
            .report
            .runs
            .iter()
            .any(|run| run.arm == Arm::CodeGraph && run.index_queries == 1)
    );
    assert!(
        root.join("work/run-ts-blog-codegraph-ts-render-list-0/.codegraph/fake-index.json")
            .is_file()
    );
    assert!(
        !root
            .join("work/run-ts-blog-none-ts-render-list-0/.codegraph")
            .exists()
    );

    let json = std::fs::read_to_string(result.files.json).expect("read json");
    assert!(json.contains("\"synthetic\": true"));
    let markdown = std::fs::read_to_string(result.files.markdown).expect("read markdown");
    assert!(markdown.contains("SYNTHETIC (fake engine, proves the harness, not CodeGraph)"));
}

#[test]
fn real_engine_requires_yes() {
    let choice = EngineChoice::Real(EngineKind::Claude);
    let err = ensure_real_engine_allowed(choice, false, 3, 2, 13).expect_err("must refuse");
    assert!(err.to_string().contains("--yes"));
    assert!(err.to_string().contains("est. cost unknown"));
    ensure_real_engine_allowed(choice, true, 3, 2, 13).expect("yes allows");
    ensure_real_engine_allowed(EngineChoice::Fake, false, 3, 2, 13).expect("fake is free");
    assert_eq!(
        cost_warning(choice, 3, 2, 13).expect("warning"),
        "3 runs × 2 arms × 13 tasks, est. cost unknown"
    );
}

#[tokio::test]
async fn report_marks_synthetic_runs() {
    let root = scratch("synthetic-report");
    let suite = write_mini_suite(&root);
    let mut options = options(&root, 1, vec![Arm::CodeGraph]);
    options.codegraph_version = Some(CODEGRAPH_VERSION.to_string());
    let result = run_benchmark(&suite, &options, Arc::new(FakeEngine), fake_index())
        .await
        .expect("benchmark");
    let markdown = std::fs::read_to_string(result.files.markdown).expect("read markdown");
    assert!(markdown.contains("SYNTHETIC (fake engine, proves the harness, not CodeGraph)"));
    assert!(result.report.meta.synthetic);
    assert_eq!(
        result.report.meta.codegraph_version.as_deref(),
        Some(CODEGRAPH_VERSION)
    );
}

#[tokio::test]
async fn missing_codegraph_is_skipped_not_downloaded() {
    let root = scratch("missing-codegraph");
    let suite = write_mini_suite(&root);

    let data = DataDir::from_flag(&root.join("data")).expect("data dir");
    assert!(
        resolve_codegraph_install(Some(&data), None)
            .expect("empty install map")
            .is_none()
    );

    let install_dir = root.join(format!("codegraph-{CODEGRAPH_VERSION}"));
    let binary_name = if cfg!(windows) {
        "codegraph.exe"
    } else {
        "codegraph"
    };
    let binary = install_dir.join(binary_name);
    std::fs::create_dir_all(&install_dir).expect("install dir");
    std::fs::write(&binary, b"fake codegraph").expect("fake binary");
    let mut map = InstallMap::open(&data).expect("install map");
    map.record(NewInstall {
        name: "codegraph".to_string(),
        version: Some(CODEGRAPH_VERSION.to_string()),
        path: install_dir.clone(),
        installed_by: InstalledBy::User,
        project_root: None,
        user_chosen_location: true,
    })
    .expect("record install");
    let resolved = resolve_codegraph_install(Some(&data), None)
        .expect("resolve install")
        .expect("recorded binary");
    assert_eq!(resolved.binary.path(), binary);
    assert_eq!(resolved.version, CODEGRAPH_VERSION);
    assert_eq!(resolved.install_dir.as_deref(), Some(install_dir.as_path()));

    let missing_bin = root.join("codegraph-not-installed.exe");
    assert!(
        resolve_codegraph_install(Some(&data), Some(&missing_bin))
            .expect("missing explicit binary")
            .is_none()
    );
    let result = run_benchmark(
        &suite,
        &options(&root, 1, vec![Arm::CodeGraph]),
        Arc::new(FakeEngine),
        Arc::new(NoIndex),
    )
    .await
    .expect("benchmark");

    assert!(result.report.runs.is_empty());
    assert_eq!(result.report.skipped_arms.len(), 1);
    assert!(
        result.report.skipped_arms[0]
            .reason
            .contains("CodeGraph not installed")
    );
    assert!(result.files.markdown.is_file());
    assert!(!missing_bin.exists());
}

#[test]
fn correctness_checks_are_applied() {
    let facts = Check::Facts {
        facts: vec![FileLine {
            path: "src/render.ts".to_string(),
            line: 3,
        }],
    };
    let pass = evaluate_check(
        &facts,
        "see src/render.ts:3 for the definition",
        Path::new("."),
    )
    .expect("facts check");
    assert!(pass.passed);
    assert_eq!(pass.score, 1.0);
    let fail =
        evaluate_check(&facts, "see src/render.ts:4 instead", Path::new(".")).expect("facts check");
    assert!(!fail.passed);
    assert_eq!(fail.score, 0.0);

    let command = Check::Command {
        argv: vec!["cargo".to_string(), "--version".to_string()],
        cwd: PathBuf::from("."),
    };
    let root = scratch("command-check-inline");
    let result = evaluate_check(&command, "", &root).expect("command check");
    assert!(result.passed, "{}", result.detail);
}

#[test]
fn suite_toml_roundtrip_and_rejects_unknown_fields() {
    let path = workspace_root().join("bench/suites/m6.toml");
    let suite = forge_bench::suite::Suite::load(&path).expect("load suite");
    let roundtrip = forge_bench::suite::Suite::parse(&suite.to_toml()).expect("roundtrip");
    assert_eq!(roundtrip, suite);
    let err = forge_bench::suite::Suite::parse(
        "[[repos]]\nname = \"x\"\npath = \"x\"\nunexpected = \"no\"\n",
    )
    .expect_err("unknown key must fail");
    assert!(err.to_string().contains("unknown key"));
}

#[test]
fn stats_median_spread_disagreement() {
    let runs = vec![
        outcome("t1", "r1", Arm::None, true, 100, 10),
        outcome("t1", "r1", Arm::None, true, 300, 30),
        outcome("t1", "r1", Arm::CodeGraph, false, 40, 5),
        outcome("t1", "r1", Arm::CodeGraph, false, 60, 7),
    ];
    let stats = forge_bench::stats::summarize(&runs);
    let none = stats
        .arms
        .iter()
        .find(|arm| arm.arm == Arm::None)
        .expect("none stats");
    assert_eq!(none.median_input_tokens, 200.0);
    assert_eq!(none.min_wall_ms, 10);
    assert_eq!(none.max_wall_ms, 30);
    assert_eq!(stats.disagreements.len(), 1);
    assert_eq!(stats.disagreements[0].task_id, "t1");
}

#[test]
fn facts_check_requires_path_line() {
    assert!(FileLine::parse("src/a.rs:12").is_ok());
    assert!(FileLine::parse("src/a.rs").is_err());
    assert!(FileLine::parse("src/a.rs:0").is_err());
}

#[test]
fn command_check_runs_in_fence() {
    let command = Check::Command {
        argv: vec!["cargo".to_string(), "--version".to_string()],
        cwd: PathBuf::from("."),
    };
    let root = scratch("command-check-fence");
    let result = evaluate_check(&command, "", &root).expect("command check");
    assert!(result.passed, "{}", result.detail);
    assert!(root.join(".forge/tmp").is_dir());
}

#[tokio::test]
async fn fake_engine_does_real_work_on_fixture() {
    let root = scratch("fake-real-work");
    let suite = write_mini_suite(&root);
    let result = run_benchmark(
        &suite,
        &options(&root, 1, vec![Arm::None]),
        Arc::new(FakeEngine),
        fake_index(),
    )
    .await
    .expect("benchmark");
    let run = result.report.runs.first().expect("one run");
    assert!(run.file_reads > 0);
    assert!(run.answer.contains("src/render.ts:3"));
    assert!(run.check.passed);
}

#[tokio::test]
async fn none_arm_has_no_index_dir_or_mcp() {
    let root = scratch("none-arm-shape");
    let suite = write_mini_suite(&root);
    run_benchmark(
        &suite,
        &options(&root, 1, vec![Arm::None]),
        Arc::new(FakeEngine),
        fake_index(),
    )
    .await
    .expect("benchmark");
    assert!(
        !root
            .join("work/run-ts-blog-none-ts-render-list-0/.codegraph")
            .exists()
    );
}

#[tokio::test]
async fn codegraph_arm_copy_has_prebuilt_index() {
    let root = scratch("codegraph-arm-shape");
    let suite = write_mini_suite(&root);
    let result = run_benchmark(
        &suite,
        &options(&root, 1, vec![Arm::CodeGraph]),
        Arc::new(FakeEngine),
        fake_index(),
    )
    .await
    .expect("benchmark");
    assert!(
        root.join("work/run-ts-blog-codegraph-ts-render-list-0/.codegraph/fake-index.json")
            .is_file()
    );
    assert_eq!(result.report.index_builds.len(), 1);
}

#[tokio::test]
async fn report_snapshot_synthetic_header() {
    let root = scratch("report-header");
    let suite = write_mini_suite(&root);
    let result = run_benchmark(
        &suite,
        &options(&root, 1, vec![Arm::None]),
        Arc::new(FakeEngine),
        fake_index(),
    )
    .await
    .expect("benchmark");
    let markdown = std::fs::read_to_string(result.files.markdown).expect("markdown");
    let header = markdown.lines().take(3).collect::<Vec<_>>().join("\n");
    insta::assert_snapshot!(header, @"
    # Code-index benchmark report

    **SYNTHETIC (fake engine, proves the harness, not CodeGraph).**
    ");
}

#[test]
fn bench_default_engine_is_fake() {
    use clap::Parser;
    use forge_bench::cli::{BenchCommand, Cli, EngineArg};

    let cli =
        Cli::try_parse_from(["forge-bench", "run", "--suite", "suite.toml"]).expect("parse cli");
    let BenchCommand::Run(args) = cli.command else {
        panic!("expected run command");
    };
    assert_eq!(args.engine, EngineArg::Fake);
    assert!(!args.yes);
}

fn outcome(
    task_id: &str,
    repo: &str,
    arm: Arm,
    passed: bool,
    tokens: u64,
    wall_ms: u64,
) -> forge_bench::engine::RunOutcome {
    forge_bench::engine::RunOutcome {
        task_id: task_id.to_string(),
        repo: repo.to_string(),
        category: "question".to_string(),
        arm,
        engine: "fake".to_string(),
        in_tokens: tokens,
        out_tokens: 10,
        cost_micros: None,
        tool_calls: 1,
        file_reads: 1,
        index_queries: u64::from(arm == Arm::CodeGraph),
        wall_ms,
        retries: 0,
        answer: String::new(),
        check: forge_bench::check::CheckResult {
            passed,
            score: if passed { 1.0 } else { 0.0 },
            detail: String::new(),
        },
        skipped: false,
        skip_reason: None,
    }
}

#[test]
fn real_engine_needs_yes_flag() {
    real_engine_requires_yes();
}
