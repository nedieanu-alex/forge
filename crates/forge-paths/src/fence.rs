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
    ("ANDROID_SDK_ROOT", "android/sdk"),
    ("ANDROID_AVD_HOME", "android/avd"),
    ("PLAYWRIGHT_BROWSERS_PATH", "browser/playwright"),
    ("TEMP", "tmp"),
    ("TMP", "tmp"),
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
    "ANDROID_SDK_ROOT",
    "ANDROID_AVD_HOME",
    "PLAYWRIGHT_BROWSERS_PATH",
    "TEMP",
    "TMP",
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
        Self::build(&project.forge_dir(), project.root(), parent_env)
    }

    /// Fence for tools that are not tied to a project; folders live in the data folder.
    pub fn for_data(data: &DataDir) -> Result<Self, PathsError> {
        Self::for_data_with(data, &real_env)
    }

    /// Like `for_data`, with the parent environment supplied (for tests).
    pub fn for_data_with(
        data: &DataDir,
        parent_env: &dyn Fn(&str) -> Option<OsString>,
    ) -> Result<Self, PathsError> {
        Self::build(data.root(), data.root(), parent_env)
    }

    fn build(
        base: &Path,
        cwd: &Path,
        parent_env: &dyn Fn(&str) -> Option<OsString>,
    ) -> Result<Self, PathsError> {
        let mut vars = Vec::with_capacity(FENCE_TABLE.len());
        for (name, sub) in FENCE_TABLE {
            let kept = KEEP_IF_SET
                .contains(name)
                .then(|| parent_env(name))
                .flatten()
                .filter(|value| !value.is_empty());
            if let Some(value) = kept {
                vars.push((*name, PathBuf::from(value)));
                continue;
            }
            let dir = sub.split('/').fold(base.to_path_buf(), |p, s| p.join(s));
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
}
