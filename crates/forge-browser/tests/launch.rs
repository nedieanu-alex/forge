#![allow(clippy::expect_used, clippy::unwrap_used)]

use std::ffi::OsString;

use forge_browser::launch::{chrome_spec, profile_dir};
use forge_paths::fence::ProcessFence;
use forge_paths::os::spawn_in_process_tree;
use forge_paths::project::ProjectDirs;

#[test]
fn launch_spawns_without_console_window() {
    let temp = tempfile::tempdir().expect("temp");
    let project_root = temp.path().join("project");
    std::fs::create_dir_all(&project_root).expect("project");
    let project = ProjectDirs::open(&project_root).expect("project dirs");
    let fence = ProcessFence::for_project(&project).expect("fence");
    let profile = profile_dir(&project_root);
    std::fs::create_dir_all(&profile).expect("profile");
    let binary = std::path::Path::new(env!("CARGO_BIN_EXE_forge-fake-chrome"));
    let mut spec = chrome_spec(&fence, binary, &profile);
    let out = temp.path().join("fake-chrome-out.txt");
    spec.env_overrides.push((
        OsString::from("FORGE_FAKE_CHROME_OUT"),
        out.as_os_str().to_os_string(),
    ));
    let mut child = spawn_in_process_tree(&spec).expect("spawn fake chrome");
    let status = child.wait().expect("wait");
    assert_eq!(status.code, Some(0));
    let text = std::fs::read_to_string(&out).expect("probe output");
    let mut lines = text.lines();
    let console = lines.next().unwrap_or("");
    assert!(
        matches!(console, "hidden" | "absent"),
        "console was {console}"
    );
    let args = lines.collect::<Vec<_>>().join("\n");
    assert!(args.contains("--headless=new"));
    assert!(args.contains("--no-default-browser-check"));
    assert!(!args.contains("--no-sandbox"));
}
