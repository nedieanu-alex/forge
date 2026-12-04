//! Chrome process construction and contained launching.

use std::ffi::OsString;
use std::io;
use std::path::{Path, PathBuf};

use forge_paths::fence::ProcessFence;
use forge_paths::os::{ContainedChild, ProcessSpec, spawn_in_process_tree};

/// Browser profile inside one project. Agent tabs still receive disposable contexts; this
/// profile is for the user's persistent "My tabs" only.
pub fn profile_dir(project_root: &Path) -> PathBuf {
    project_root.join(".forge").join("browser").join("profile")
}

/// Construct the exact Chrome process specification. Pure apart from path joining.
pub fn chrome_spec(fence: &ProcessFence, binary: &Path, profile: &Path) -> ProcessSpec {
    let args = chrome_args(profile)
        .into_iter()
        .map(OsString::from)
        .collect::<Vec<_>>();
    let mut spec = fence.process_spec(binary, args);
    spec.cwd = profile.to_path_buf();
    spec
}

/// Chrome arguments as strings for snapshot-style tests.
pub fn chrome_args(profile: &Path) -> Vec<String> {
    vec![
        "--headless=new".into(),
        "--remote-debugging-port=0".into(),
        format!("--user-data-dir={}", profile.display()),
        "--no-first-run".into(),
        "--no-default-browser-check".into(),
        "--disable-background-networking".into(),
        "--disable-component-update".into(),
        "--disable-sync".into(),
        "--disable-breakpad".into(),
        "--disable-features=Translate,MediaRouter,OptimizationHints,NetworkServiceSandbox".into(),
        "--password-store=basic".into(),
        "--use-mock-keychain".into(),
        "--deny-permission-prompts".into(),
    ]
}

/// Spawn Chrome inside the project's process tree. Windows creation uses `CREATE_NO_WINDOW`
/// through `spawn_in_process_tree`; no console window is created for Chrome or helpers.
pub fn launch_chrome(
    fence: &ProcessFence,
    binary: &Path,
    project_root: &Path,
) -> io::Result<ContainedChild> {
    let profile = profile_dir(project_root);
    std::fs::create_dir_all(&profile)?;
    // An earlier Chrome's port file names a dead port; the wait for CDP would read it before
    // the new Chrome writes its own.
    match std::fs::remove_file(profile.join("DevToolsActivePort")) {
        Ok(()) => {}
        Err(err) if err.kind() == io::ErrorKind::NotFound => {}
        Err(err) => return Err(err),
    }
    spawn_in_process_tree(&chrome_spec(fence, binary, &profile))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn launch_args_use_private_profile_and_no_default_profile() {
        let profile = Path::new("project/.forge/browser/profile");
        let args = chrome_args(profile);
        let joined = args.join(" ");
        assert!(joined.contains("--headless=new"));
        assert!(joined.contains("--remote-debugging-port=0"));
        assert!(joined.contains("--user-data-dir=project/.forge/browser/profile"));
        assert!(joined.contains("--no-default-browser-check"));
        assert!(joined.contains("--disable-background-networking"));
        assert!(joined.contains("--disable-component-update"));
        assert!(joined.contains("NetworkServiceSandbox"));
        assert!(joined.contains("--use-mock-keychain"));
        assert!(!joined.contains("--no-sandbox"));
        assert!(!joined.contains("--remote-allow-origins"));
    }
}
