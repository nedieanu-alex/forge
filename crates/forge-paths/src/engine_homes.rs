//! Read-only locations of files the engine CLIs keep for themselves. Forge only reads these
//! (D134); it never writes into another tool's folder.

use std::ffi::OsString;
use std::path::PathBuf;

/// Codex's home folder: `CODEX_HOME`, else `.codex` in the user's home.
pub fn codex_home() -> Option<PathBuf> {
    codex_home_from(
        std::env::var_os("CODEX_HOME"),
        std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }),
    )
}

fn codex_home_from(codex_home: Option<OsString>, user_home: Option<OsString>) -> Option<PathBuf> {
    if let Some(dir) = codex_home.filter(|dir| !dir.is_empty()) {
        return Some(PathBuf::from(dir));
    }
    user_home
        .filter(|home| !home.is_empty())
        .map(|home| PathBuf::from(home).join(".codex"))
}

/// Codex's own model list, refreshed by Codex itself.
pub fn codex_models_cache() -> Option<PathBuf> {
    codex_home().map(|home| home.join("models_cache.json"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codex_home_prefers_the_env_override() {
        assert_eq!(
            codex_home_from(Some("X:/codex".into()), Some("X:/home".into())),
            Some(PathBuf::from("X:/codex"))
        );
        assert_eq!(
            codex_home_from(Some("".into()), Some("X:/home".into())),
            Some(PathBuf::from("X:/home").join(".codex"))
        );
        assert_eq!(codex_home_from(None, None), None);
    }
}
