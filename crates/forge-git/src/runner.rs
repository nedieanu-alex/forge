use std::ffi::OsString;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicU64, Ordering};

use forge_paths::fence::ProcessFence;

use crate::GitError;

static NEXT_TEMP: AtomicU64 = AtomicU64::new(0);

/// The one process boundary for every git invocation Forge makes.
#[derive(Clone)]
pub(crate) struct GitRunner {
    fence: ProcessFence,
    scratch: PathBuf,
    empty_hooks: PathBuf,
}

impl GitRunner {
    pub(crate) fn new(fence: ProcessFence, scratch: PathBuf) -> Result<Self, GitError> {
        std::fs::create_dir_all(&scratch)?;
        let empty_hooks = scratch.join("empty-hooks");
        std::fs::create_dir_all(&empty_hooks)?;
        Ok(GitRunner {
            fence,
            scratch,
            empty_hooks,
        })
    }

    pub(crate) fn temp_path(&self, purpose: &str) -> PathBuf {
        let n = NEXT_TEMP.fetch_add(1, Ordering::Relaxed);
        self.scratch
            .join(format!("git-{purpose}-{}-{n}", std::process::id()))
    }

    pub(crate) async fn raw(
        &self,
        repo: &Path,
        args: &[OsString],
        index: Option<&Path>,
    ) -> Result<std::process::Output, GitError> {
        self.raw_stdin(repo, args, index, None).await
    }

    pub(crate) async fn raw_stdin(
        &self,
        repo: &Path,
        args: &[OsString],
        index: Option<&Path>,
        input: Option<Vec<u8>>,
    ) -> Result<std::process::Output, GitError> {
        let fence = self.fence.clone();
        let repo = repo.to_path_buf();
        let args: Vec<OsString> = args.to_vec();
        let index = index.map(Path::to_path_buf);
        let empty_hooks = self.empty_hooks.clone();
        tokio::task::spawn_blocking(move || {
            let mut cmd = fence.command("git");
            cmd.arg("-C")
                .arg(repo)
                .arg("-c")
                .arg("user.name=Forge")
                .arg("-c")
                .arg("user.email=forge@localhost");
            let mut hooks = OsString::from("core.hooksPath=");
            hooks.push(&empty_hooks);
            cmd.arg("-c").arg(hooks);
            #[cfg(windows)]
            {
                // The user's global setting is not assumed; this is scoped to Forge's own git process.
                cmd.arg("-c").arg("core.longpaths=true");
            }
            cmd.args(args);
            cmd.env("GIT_EDITOR", "true");
            cmd.env("GIT_TERMINAL_PROMPT", "0");
            cmd.env("GIT_LITERAL_PATHSPECS", "1");
            if let Some(index) = index {
                cmd.env("GIT_INDEX_FILE", index);
            }
            if let Some(input) = input {
                cmd.stdin(Stdio::piped())
                    .stdout(Stdio::piped())
                    .stderr(Stdio::piped());
                let mut child = cmd.spawn()?;
                let stdin = child.stdin.take();
                let writer = stdin.map(|mut pipe| {
                    std::thread::spawn(move || {
                        let _ = pipe.write_all(&input);
                    })
                });
                let out = child.wait_with_output()?;
                if let Some(writer) = writer {
                    let _ = writer.join();
                }
                Ok(out)
            } else {
                cmd.output()
            }
        })
        .await
        .map_err(|_| GitError::Join)?
        .map_err(GitError::Io)
    }

    pub(crate) async fn ok(
        &self,
        repo: &Path,
        args: &[OsString],
        index: Option<&Path>,
    ) -> Result<std::process::Output, GitError> {
        let out = self.raw(repo, args, index).await?;
        if out.status.success() {
            return Ok(out);
        }
        Err(git_failure(args, &out))
    }

    pub(crate) async fn stdout(
        &self,
        repo: &Path,
        args: &[OsString],
        index: Option<&Path>,
    ) -> Result<String, GitError> {
        let out = self.ok(repo, args, index).await?;
        String::from_utf8(out.stdout)
            .map(|text| text.trim().to_owned())
            .map_err(|_| GitError::NonUtf8Path)
    }
}

pub(crate) fn git_failure(args: &[OsString], out: &std::process::Output) -> GitError {
    GitError::Git {
        args: args
            .first()
            .map(|a| a.to_string_lossy().into_owned())
            .unwrap_or_default(),
        stderr: String::from_utf8_lossy(&out.stderr).trim().to_owned(),
    }
}
