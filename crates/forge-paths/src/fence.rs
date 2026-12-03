//! `ProcessFence`: the one place that decides the environment and console of every child
//! process Forge starts. "Home" folders point into the project (or the data folder), and on
//! Windows the child gets a hidden console that its console descendants inherit.

use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};
use std::process::Command;

use crate::project::ProjectDirs;
use crate::{DataDir, PathsError};

/// (variable, folder below the fence root). The LOCAL-FIRST list.
const FENCE_TABLE: &[(&str, &str)] = &[
    ("CARGO_HOME", "tools/cargo"),
    ("RUSTUP_HOME", "tools/rustup"),
    ("npm_config_cache", "cache/npm"),
    ("npm_config_prefix", "tools/npm"),
    ("PIP_CACHE_DIR", "cache/pip"),
    ("PIPX_HOME", "tools/pipx"),
    ("UV_CACHE_DIR", "cache/uv"),
    ("GRADLE_USER_HOME", "cache/gradle"),
    ("ANDROID_HOME", "android/sdk"),
    ("ANDROID_SDK_ROOT", "android/sdk"),
    ("ANDROID_AVD_HOME", "android/avd"),
    ("PLAYWRIGHT_BROWSERS_PATH", "browser/playwright"),
    ("TEMP", "tmp"),
    ("TMP", "tmp"),
    #[cfg(unix)]
    ("TMPDIR", "tmp"),
    #[cfg(unix)]
    ("XDG_CACHE_HOME", "cache/xdg"),
    #[cfg(unix)]
    ("XDG_DATA_HOME", "tools/xdg-data"),
    #[cfg(unix)]
    ("XDG_CONFIG_HOME", "tools/xdg-config"),
];

/// Every variable the fence sets (XDG_* only on macOS/Linux).
pub const FENCED_VARS: &[&str] = &[
    "CARGO_HOME",
    "RUSTUP_HOME",
    "npm_config_cache",
    "npm_config_prefix",
    "PIP_CACHE_DIR",
    "PIPX_HOME",
    "UV_CACHE_DIR",
    "GRADLE_USER_HOME",
    "ANDROID_HOME",
    "ANDROID_SDK_ROOT",
    "ANDROID_AVD_HOME",
    "PLAYWRIGHT_BROWSERS_PATH",
    "TEMP",
    "TMP",
    #[cfg(unix)]
    "TMPDIR",
    #[cfg(unix)]
    "XDG_CACHE_HOME",
    #[cfg(unix)]
    "XDG_DATA_HOME",
    #[cfg(unix)]
    "XDG_CONFIG_HOME",
];

/// Toolchain homes the user may already have set up (user answer 1): when the parent has one
/// set, the fence keeps it instead of redirecting it into the project.
pub const KEEP_IF_SET: &[&str] = &[
    "CARGO_HOME",
    "RUSTUP_HOME",
    "ANDROID_HOME",
    "ANDROID_SDK_ROOT",
    "ANDROID_AVD_HOME",
];

/// Environment and console rules for child processes.
#[derive(Debug, Clone)]
pub struct ProcessFence {
    root: PathBuf,
    vars: Vec<(&'static str, PathBuf)>,
}

fn real_env(name: &str) -> Option<OsString> {
    std::env::var_os(name)
}

/// True when `cargo` or `rustup` is found in a folder of the given PATH value.
fn rust_install_on_path(path: &Option<OsString>) -> bool {
    let Some(path) = path else { return false };
    let names: &[&str] = if cfg!(windows) {
        &["cargo.exe", "rustup.exe"]
    } else {
        &["cargo", "rustup"]
    };
    std::env::split_paths(path).any(|dir| names.iter().any(|n| dir.join(n).is_file()))
}

fn valid_slug(slug: &str) -> bool {
    slug.len() >= 3
        && slug.len() <= 64
        && slug.bytes().next().is_some_and(|b| b.is_ascii_lowercase())
        && slug
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        && !slug.ends_with('-')
        && !slug.contains("--")
}

impl ProcessFence {
    /// Fence for work inside a project; reads the real environment for `KEEP_IF_SET`.
    pub fn for_project(project: &ProjectDirs) -> Result<Self, PathsError> {
        Self::for_project_with(project, &real_env)
    }

    /// Like `for_project`, with the parent environment supplied (for tests).
    pub fn for_project_with(
        project: &ProjectDirs,
        parent_env: &dyn Fn(&str) -> Option<OsString>,
    ) -> Result<Self, PathsError> {
        project.ensure()?;
        Self::build(&project.forge_dir(), project.root(), parent_env, false)
    }

    /// Fence for one editing head. Its cwd is the head worktree and every fenced folder,
    /// including TEMP/TMP/cache, lives inside `<project>/.forge/worktrees/<slug>.scratch`.
    /// `slug` must already be a validated core `HeadSlug`; this check is a second boundary.
    pub fn for_head(project: &ProjectDirs, slug: &str) -> Result<Self, PathsError> {
        Self::for_head_with(project, slug, &real_env)
    }

    /// Like `for_head`, with the parent environment supplied (for tests).
    pub fn for_head_with(
        project: &ProjectDirs,
        slug: &str,
        parent_env: &dyn Fn(&str) -> Option<OsString>,
    ) -> Result<Self, PathsError> {
        if !valid_slug(slug) {
            return Err(PathsError::InvalidInput("head slug"));
        }
        project.ensure()?;
        Self::build(
            &project.head_scratch(slug),
            &project.head_worktree(slug),
            parent_env,
            false,
        )
    }

    /// Fence for tools that are not tied to a project; folders live in the data folder's
    /// bounded `tmp`, which the daemon clears when it starts.
    pub fn for_data(data: &DataDir) -> Result<Self, PathsError> {
        Self::for_data_with(data, &real_env)
    }

    /// Like `for_data`, with the parent environment supplied (for tests).
    pub fn for_data_with(
        data: &DataDir,
        parent_env: &dyn Fn(&str) -> Option<OsString>,
    ) -> Result<Self, PathsError> {
        let tmp = data.tmp_dir()?;
        Self::build(&tmp, data.root(), parent_env, true)
    }

    fn build(
        base: &Path,
        cwd: &Path,
        parent_env: &dyn Fn(&str) -> Option<OsString>,
        tmp_at_base: bool,
    ) -> Result<Self, PathsError> {
        let mut vars = Vec::with_capacity(FENCE_TABLE.len());
        let get = |n: &str| parent_env(n).filter(|v| !v.is_empty());
        let rust_on_path = rust_install_on_path(&get("PATH"));
        for (name, sub) in FENCE_TABLE {
            let pair = match *name {
                "ANDROID_HOME" => Some("ANDROID_SDK_ROOT"),
                "ANDROID_SDK_ROOT" => Some("ANDROID_HOME"),
                "CARGO_HOME" => Some("RUSTUP_HOME"),
                "RUSTUP_HOME" => Some("CARGO_HOME"),
                _ => None,
            };
            if KEEP_IF_SET.contains(name) {
                if let Some(value) = get(name) {
                    vars.push((*name, PathBuf::from(value)));
                    continue;
                }
                if let Some(other) = pair
                    && let Some(value) = get(other)
                {
                    if other.starts_with("ANDROID") {
                        // Same SDK folder for both names.
                        vars.push((*name, PathBuf::from(value)));
                    }
                    // Rust pair: the user's setup is kept; the other half stays unset.
                    continue;
                }
                if matches!(*name, "CARGO_HOME" | "RUSTUP_HOME") && rust_on_path {
                    // A default install (no variables) found on PATH is the user's own.
                    continue;
                }
            }
            let dir = if tmp_at_base && *sub == "tmp" {
                base.to_path_buf()
            } else {
                sub.split('/').fold(base.to_path_buf(), |p, s| p.join(s))
            };
            if dir.exists() && !dir.is_dir() {
                return Err(PathsError::NotADirectory(dir));
            }
            std::fs::create_dir_all(&dir).map_err(|source| PathsError::Create {
                path: dir.clone(),
                source,
            })?;
            vars.push((*name, dir));
        }
        Ok(ProcessFence {
            root: cwd.to_path_buf(),
            vars,
        })
    }

    /// The variables this fence sets, with their folders.
    pub fn vars(&self) -> &[(&'static str, PathBuf)] {
        &self.vars
    }

    /// A command with the fenced environment, the fence root as working folder and (on
    /// Windows) a hidden console. The target folders already exist (made when the fence was built).
    pub fn command(&self, program: impl AsRef<OsStr>) -> Command {
        let mut cmd = Command::new(program);
        cmd.current_dir(&self.root);
        self.apply(&mut cmd);
        cmd
    }

    /// A contained-process specification with the fenced environment and the fence root as
    /// working folder. All three streams default to pipes so a supervisor can drain them.
    pub fn process_spec<I, S>(&self, program: impl AsRef<OsStr>, args: I) -> crate::os::ProcessSpec
    where
        I: IntoIterator<Item = S>,
        S: AsRef<OsStr>,
    {
        crate::os::ProcessSpec {
            program: program.as_ref().to_os_string(),
            args: args
                .into_iter()
                .map(|arg| arg.as_ref().to_os_string())
                .collect(),
            env_removals: Vec::new(),
            env_overrides: self
                .vars
                .iter()
                .map(|(name, dir)| (OsString::from(*name), dir.as_os_str().to_os_string()))
                .collect(),
            cwd: self.root.clone(),
            stdin: crate::os::StdioMode::Pipe,
            stdout: crate::os::StdioMode::Pipe,
            stderr: crate::os::StdioMode::Pipe,
        }
    }

    /// Apply the environment and the hidden console to a command. Does not change its
    /// working folder or stdio. Windows: sets the creation flags, replacing any set earlier.
    pub fn apply(&self, cmd: &mut Command) {
        for (name, dir) in &self.vars {
            cmd.env(name, dir);
        }
        crate::os::hide_child_console(cmd);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn table_and_public_list_agree() {
        let names: Vec<&str> = FENCE_TABLE.iter().map(|(n, _)| *n).collect();
        assert_eq!(names, FENCED_VARS);
        for kept in KEEP_IF_SET {
            assert!(FENCED_VARS.contains(kept));
        }
    }

    #[test]
    fn head_fence_points_everything_inside_head_scratch() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../target/unit-tmp/head-fence-project");
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).expect("mkdir");
        let project = ProjectDirs::open(&root).expect("project");
        let fence =
            ProcessFence::for_head_with(&project, "h1-test-head", &|_| None).expect("fence");
        let scratch = project.head_scratch("h1-test-head");
        for (name, dir) in fence.vars() {
            assert!(
                dir.starts_with(&scratch),
                "{name} points outside scratch: {dir:?} not under {scratch:?}"
            );
        }
        let spec = fence.process_spec("engine", ["--version"]);
        assert_eq!(spec.cwd, project.head_worktree("h1-test-head"));
        assert!(
            spec.env_overrides
                .iter()
                .all(|(_, dir)| std::path::Path::new(dir).starts_with(&scratch)),
            "every process env override must stay in scratch"
        );
    }
}
