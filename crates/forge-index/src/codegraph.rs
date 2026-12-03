//! CodeGraph CLI backend. Every invocation is allow-listed, tree-contained and run with
//! telemetry disabled. Exact CLI details marked V1-V6 are unverified until the first manual
//! real-download check in the M6 plan.

use std::ffi::OsString;
use std::io::Read;
use std::path::PathBuf;
use std::thread;
use std::time::{Duration, Instant};

use forge_core::index::{ExploreTool, Explored, IndexError, IndexKind, RepoRoot};
use forge_paths::fence::ProcessFence;
use forge_paths::os::{self, ProcessExit, ProcessSpec};

use crate::{
    BoxFuture, BuildStats, CancelToken, DiskState, Index, InstalledBinary, Progress, SyncStats,
};

const STDOUT_CAP_BYTES: usize = 8 * 1024 * 1024;
const STDERR_CAP_BYTES: usize = 64 * 1024;
const STATUS_TIMEOUT: Duration = Duration::from_secs(30);
const BUILD_TIMEOUT: Duration = Duration::from_secs(30 * 60);
const SYNC_TIMEOUT: Duration = Duration::from_secs(2 * 60);
const EXPLORE_TIMEOUT: Duration = Duration::from_secs(30);
const VERSION_TIMEOUT: Duration = Duration::from_secs(5);
const POLL: Duration = Duration::from_millis(10);

/// CodeGraph backend. Construction requires a validated installed binary, so a backend that
/// points nowhere cannot exist.
#[derive(Debug, Clone)]
pub struct CodeGraph {
    bin: InstalledBinary,
    fence: ProcessFence,
}

impl CodeGraph {
    /// Build a backend from an installed binary and the fence it must run inside.
    pub fn new(bin: InstalledBinary, fence: ProcessFence) -> Self {
        CodeGraph { bin, fence }
    }

    /// The executable path.
    pub fn binary(&self) -> &std::path::Path {
        self.bin.path()
    }

    fn spec(&self, root: &RepoRoot, args: &[&str]) -> ProcessSpec {
        validate_argv(args);
        let mut spec = self
            .fence
            .process_spec(self.bin.path().as_os_str(), args.iter().map(OsString::from));
        spec.cwd = root.path().to_path_buf();
        spec.env_overrides.extend([
            (OsString::from("CODEGRAPH_TELEMETRY"), OsString::from("0")),
            (OsString::from("DO_NOT_TRACK"), OsString::from("1")),
        ]);
        spec
    }

    async fn run(
        &self,
        root: &RepoRoot,
        args: &[&str],
        timeout: Duration,
        cancel: &CancelToken,
    ) -> Result<ProcessOutput, IndexError> {
        let spec = self.spec(root, args);
        let cancel = cancel.clone();
        tokio::task::spawn_blocking(move || run_process(&spec, timeout, &cancel))
            .await
            .map_err(|err| IndexError::Backend(format!("process runner joined badly: {err}")))?
    }

    async fn status_stats(&self, root: &RepoRoot) -> Result<(u32, u32), IndexError> {
        match self.status(root).await? {
            DiskState::Present { files, symbols } => Ok((files, symbols)),
            DiskState::Absent => Ok((0, 0)),
            DiskState::Invalid { reason } => Err(IndexError::Backend(reason)),
        }
    }
}

impl Index for CodeGraph {
    fn kind(&self) -> IndexKind {
        IndexKind::CodeGraph
    }

    fn explore_tool(&self) -> ExploreTool {
        ExploreTool {
            name: "codegraph_explore".into(),
            description: "Explore the repository's CodeGraph index with a natural-language code question. Answers reflect the project root index and may omit a head's uncommitted worktree edits.".into(),
        }
    }

    fn status<'a>(&'a self, root: &'a RepoRoot) -> BoxFuture<'a, Result<DiskState, IndexError>> {
        Box::pin(async move {
            if !root.path().join(".codegraph").exists() {
                return Ok(DiskState::Absent);
            }
            let cancel = CancelToken::new();
            // V6 unverified: `status --json --strict` shape and its behavior on a half-built index.
            let output = self
                .run(
                    root,
                    &["status", "--json", "--strict"],
                    STATUS_TIMEOUT,
                    &cancel,
                )
                .await?;
            Ok(parse_status_output(&output.stdout))
        })
    }

    fn build<'a>(
        &'a self,
        root: &'a RepoRoot,
        progress: &'a dyn Progress,
        cancel: &'a CancelToken,
    ) -> BoxFuture<'a, Result<BuildStats, IndexError>> {
        Box::pin(async move {
            // V4 unverified: whether `init` needs a non-interactive flag, and whether rebuilds
            // must use `index`. The plan records `init` as build and `index` as rebuild.
            let command = if root.path().join(".codegraph").exists() {
                "index"
            } else {
                "init"
            };
            let output = self.run(root, &[command], BUILD_TIMEOUT, cancel).await?;
            if let Some(pct) = parse_percent(&output.stdout) {
                progress.report(Some(pct), "codegraph build");
            }
            let (files, symbols) = self.status_stats(root).await?;
            Ok(BuildStats { files, symbols })
        })
    }

    fn sync<'a>(
        &'a self,
        root: &'a RepoRoot,
        cancel: &'a CancelToken,
    ) -> BoxFuture<'a, Result<SyncStats, IndexError>> {
        Box::pin(async move {
            self.run(root, &["sync"], SYNC_TIMEOUT, cancel).await?;
            let (files, symbols) = self.status_stats(root).await?;
            Ok(SyncStats {
                files,
                symbols,
                changed: true,
            })
        })
    }

    fn explore<'a>(
        &'a self,
        root: &'a RepoRoot,
        query: &'a forge_core::index::ExploreQuery,
    ) -> BoxFuture<'a, Result<Explored, IndexError>> {
        Box::pin(async move {
            // V3 unverified: exact `explore --json` shape and whether it equals the MCP tool output.
            let output = self
                .run(
                    root,
                    &["explore", query.as_str(), "--json"],
                    EXPLORE_TIMEOUT,
                    &CancelToken::new(),
                )
                .await?;
            let text = parse_explore_output(&output.stdout)?;
            Ok(Explored::new(text, false))
        })
    }
}

fn validate_argv(args: &[&str]) {
    let Some(command) = args.first() else {
        return;
    };
    debug_assert!(matches!(
        *command,
        "init" | "index" | "sync" | "status" | "explore" | "--version"
    ));
    debug_assert!(
        args.iter()
            .skip(1)
            .all(|arg| !matches!(*arg, "install" | "uninstall" | "serve"))
    );
}

fn parse_percent(output: &[u8]) -> Option<u8> {
    let text = String::from_utf8_lossy(output);
    text.split_whitespace().find_map(|word| {
        word.strip_suffix('%')
            .and_then(|number| number.parse::<u8>().ok())
    })
}

fn json_number(value: &serde_json::Value, keys: &[&str]) -> Option<u32> {
    keys.iter().find_map(|key| {
        value
            .get(*key)
            .and_then(|number| number.as_u64())
            .and_then(|number| u32::try_from(number).ok())
    })
}

fn nested_stats(value: &serde_json::Value) -> &serde_json::Value {
    value.get("stats").unwrap_or(value)
}

fn parse_status_output(output: &[u8]) -> DiskState {
    let text = String::from_utf8_lossy(output);
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return DiskState::Invalid {
            reason: "codegraph status returned no output".into(),
        };
    }
    let Ok(value) = serde_json::from_str::<serde_json::Value>(trimmed) else {
        return DiskState::Invalid {
            reason: "codegraph status output was not JSON".into(),
        };
    };
    let stats = nested_stats(&value);
    let files = json_number(
        stats,
        &["files", "file_count", "files_indexed", "indexed_files"],
    )
    .unwrap_or(0);
    let symbols = json_number(
        stats,
        &[
            "symbols",
            "symbol_count",
            "symbols_indexed",
            "indexed_symbols",
        ],
    )
    .unwrap_or(0);
    if value
        .get("valid")
        .and_then(serde_json::Value::as_bool)
        .is_some_and(|valid| !valid)
    {
        return DiskState::Invalid {
            reason: value
                .get("error")
                .or_else(|| value.get("message"))
                .and_then(serde_json::Value::as_str)
                .unwrap_or("codegraph reports an invalid index")
                .to_owned(),
        };
    }
    if value
        .get("present")
        .or_else(|| value.get("indexed"))
        .or_else(|| value.get("exists"))
        .and_then(serde_json::Value::as_bool)
        .is_some_and(|present| !present)
    {
        return DiskState::Absent;
    }
    DiskState::Present { files, symbols }
}

fn parse_explore_output(output: &[u8]) -> Result<String, IndexError> {
    let text = String::from_utf8(output.to_vec())
        .map_err(|_| IndexError::Backend("codegraph explore output was not valid UTF-8".into()))?;
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Err(IndexError::Backend(
            "codegraph explore returned no output".into(),
        ));
    }
    if let Ok(value) = serde_json::from_str::<serde_json::Value>(trimmed) {
        if let Some(answer) = value.as_str() {
            return Ok(answer.to_owned());
        }
        for key in ["text", "answer", "content", "markdown"] {
            if let Some(answer) = value.get(key).and_then(serde_json::Value::as_str) {
                return Ok(answer.to_owned());
            }
        }
    }
    // V3 unverified: tolerate a CLI that ignores `--json` and prints the same text as the MCP tool.
    Ok(trimmed.to_owned())
}

pub(crate) struct ProcessOutput {
    pub(crate) exit: ProcessExit,
    pub(crate) stdout: Vec<u8>,
    pub(crate) stderr: Vec<u8>,
}

fn read_capped(mut file: std::fs::File, cap: usize) -> std::io::Result<Vec<u8>> {
    let mut out = Vec::new();
    let mut buf = [0_u8; 8192];
    loop {
        let count = file.read(&mut buf)?;
        if count == 0 {
            return Ok(out);
        }
        let remaining = cap.saturating_sub(out.len());
        if remaining > 0 {
            out.extend_from_slice(&buf[..count.min(remaining)]);
        }
    }
}

fn spawn_reader(
    name: &'static str,
    file: Option<std::fs::File>,
    cap: usize,
) -> std::io::Result<thread::JoinHandle<std::io::Result<Vec<u8>>>> {
    thread::Builder::new()
        .name(name.into())
        .spawn(move || file.map_or_else(|| Ok(Vec::new()), |file| read_capped(file, cap)))
}

pub(crate) fn run_process(
    spec: &ProcessSpec,
    timeout: Duration,
    cancel: &CancelToken,
) -> Result<ProcessOutput, IndexError> {
    let mut child = os::spawn_in_process_tree(spec).map_err(|err| IndexError::Io {
        path: PathBuf::from(&spec.program),
        message: err.to_string(),
    })?;
    let stdout = spawn_reader("forge-index-stdout", child.take_stdout(), STDOUT_CAP_BYTES)
        .map_err(|err| IndexError::Backend(format!("cannot start stdout reader: {err}")))?;
    let stderr = spawn_reader("forge-index-stderr", child.take_stderr(), STDERR_CAP_BYTES)
        .map_err(|err| IndexError::Backend(format!("cannot start stderr reader: {err}")))?;
    let deadline = Instant::now() + timeout;
    let exit = loop {
        if cancel.is_cancelled() {
            let _ = child.terminate_tree(Duration::from_secs(2));
            let _ = child.wait();
            return Err(IndexError::Refused("operation cancelled".into()));
        }
        match child.try_wait() {
            Ok(Some(exit)) => break exit,
            Ok(None) => {}
            Err(err) => {
                let _ = child.terminate_tree(Duration::from_secs(2));
                return Err(IndexError::Backend(format!(
                    "cannot wait for codegraph: {err}"
                )));
            }
        }
        if Instant::now() >= deadline {
            let _ = child.terminate_tree(Duration::from_secs(2));
            let _ = child.wait();
            return Err(IndexError::Backend(format!(
                "codegraph did not finish within {} seconds",
                timeout.as_secs()
            )));
        }
        thread::sleep(POLL);
    };
    let stdout = stdout
        .join()
        .map_err(|_| IndexError::Backend("stdout reader panicked".into()))?
        .map_err(|err| IndexError::Backend(format!("cannot read stdout: {err}")))?;
    let stderr = stderr
        .join()
        .map_err(|_| IndexError::Backend("stderr reader panicked".into()))?
        .map_err(|err| IndexError::Backend(format!("cannot read stderr: {err}")))?;
    let output = ProcessOutput {
        exit,
        stdout,
        stderr,
    };
    if output.exit.code != Some(0) {
        let detail = String::from_utf8_lossy(&output.stderr);
        let detail = detail.trim();
        let detail = if detail.is_empty() {
            String::from_utf8_lossy(&output.stdout).trim().to_owned()
        } else {
            detail.to_owned()
        };
        return Err(IndexError::Backend(if detail.is_empty() {
            format!("codegraph exited with {:?}", output.exit)
        } else {
            detail
        }));
    }
    Ok(output)
}

pub(crate) fn smoke_version(
    bin: &std::path::Path,
    fence: &ProcessFence,
    expected_version: &str,
) -> Result<(), IndexError> {
    let mut spec = fence.process_spec(bin.as_os_str(), [OsString::from("--version")]);
    spec.env_overrides.extend([
        (OsString::from("CODEGRAPH_TELEMETRY"), OsString::from("0")),
        (OsString::from("DO_NOT_TRACK"), OsString::from("1")),
    ]);
    let output = run_process(&spec, VERSION_TIMEOUT, &CancelToken::new())?;
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    if text.contains(expected_version) {
        Ok(())
    } else {
        Err(IndexError::Backend(format!(
            "codegraph --version did not report {expected_version}"
        )))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use forge_paths::project::ProjectDirs;

    fn fixture_backend(root: &std::path::Path) -> CodeGraph {
        let project = ProjectDirs::open(root).expect("project");
        let fence = ProcessFence::for_project(&project).expect("fence");
        let bin = InstalledBinary::new(std::env::current_exe().expect("exe")).expect("bin");
        CodeGraph::new(bin, fence)
    }

    #[test]
    fn every_codegraph_call_has_telemetry_off() {
        let temp = tempfile::tempdir().expect("temp");
        let root = RepoRoot::new(temp.path()).expect("root");
        let backend = fixture_backend(temp.path());
        for args in [
            &["status", "--json", "--strict"][..],
            &["init"][..],
            &["sync"][..],
            &["explore", "query", "--json"][..],
        ] {
            let spec = backend.spec(&root, args);
            let env = spec.env_overrides;
            assert!(
                env.iter()
                    .any(|(k, v)| k == "CODEGRAPH_TELEMETRY" && v == "0")
            );
            assert!(env.iter().any(|(k, v)| k == "DO_NOT_TRACK" && v == "1"));
        }
    }

    #[test]
    fn codegraph_argv_is_allow_listed() {
        let temp = tempfile::tempdir().expect("temp");
        let root = RepoRoot::new(temp.path()).expect("root");
        let backend = fixture_backend(temp.path());
        for args in [
            &["status", "--json", "--strict"][..],
            &["index"][..],
            &["sync"][..],
            &["explore", "query", "--json"][..],
        ] {
            validate_argv(args);
            let spec = backend.spec(&root, args);
            assert!(!spec.args.iter().any(|arg| arg == "install"));
            assert!(!spec.args.iter().any(|arg| arg == "serve"));
        }
    }

    #[test]
    fn codegraph_status_json_parses_fixtures() {
        let states = [
            parse_status_output(br#"{"present":true,"files":12,"symbols":34}"#),
            parse_status_output(br#"{"present":false}"#),
            parse_status_output(br#"{"valid":false,"error":"half-built"}"#),
            parse_status_output(br#"{"stats":{"files":8,"symbols":9}}"#),
        ];
        insta::assert_json_snapshot!(
            states
                .iter()
                .map(|state| format!("{state:?}"))
                .collect::<Vec<_>>()
        );
    }

    #[test]
    fn explore_json_shapes_parse_to_text() {
        assert_eq!(
            parse_explore_output(br#"{"text":"the answer"}"#).expect("parse"),
            "the answer"
        );
        assert_eq!(
            parse_explore_output(b"plain text answer").expect("parse"),
            "plain text answer"
        );
    }
}
