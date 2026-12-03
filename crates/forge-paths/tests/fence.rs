//! Tests for the process fence environment.
#![allow(clippy::expect_used)]

use std::ffi::OsString;
use std::path::PathBuf;

use forge_paths::DataDir;
use forge_paths::fence::{FENCED_VARS, KEEP_IF_SET, ProcessFence};
use forge_paths::project::ProjectDirs;

fn scratch(name: &str) -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("forge-fence-{name}"));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("create scratch");
    dir
}

fn c_parent(name: &str) -> Option<OsString> {
    // A parent environment that points everything at C:.
    let _ = name;
    Some(OsString::from(r"C:\Users\someone\AppData\Local\Temp"))
}

fn no_parent(_: &str) -> Option<OsString> {
    None
}

#[test]
fn fence_sets_every_var_inside_project() {
    let dir = scratch("every");
    let project = ProjectDirs::open(&dir).expect("open");
    let fence = ProcessFence::for_project_with(&project, &no_parent).expect("fence");
    let names: Vec<&str> = fence.vars().iter().map(|(n, _)| *n).collect();
    assert_eq!(names, FENCED_VARS);
    for (name, path) in fence.vars() {
        assert!(
            path.starts_with(project.forge_dir()),
            "{name} = {} is outside .forge",
            path.display()
        );
        assert!(path.is_dir(), "{name} folder was not created");
    }
    let get = |n: &str| {
        fence
            .vars()
            .iter()
            .find(|(v, _)| *v == n)
            .map(|(_, p)| p.clone())
    };
    assert_eq!(get("TEMP"), Some(project.tmp()));
    assert_eq!(get("TMP"), Some(project.tmp()));
    #[cfg(unix)]
    assert_eq!(get("TMPDIR"), Some(project.tmp()));
    assert!(project.forge_dir().join(".gitignore").is_file());
}

#[test]
fn project_turn_temp_is_in_project_forge_tmp() {
    let dir = scratch("project-temp");
    let project = ProjectDirs::open(&dir).expect("open");
    let fence = ProcessFence::for_project_with(&project, &no_parent).expect("fence");
    for name in ["TEMP", "TMP"] {
        assert_eq!(value_of(&fence, name), Some(project.tmp()));
    }
    #[cfg(unix)]
    assert_eq!(value_of(&fence, "TMPDIR"), Some(project.tmp()));
}

#[test]
fn non_project_process_temp_is_the_small_data_tmp() {
    let dir = scratch("data-temp");
    let data = DataDir::from_flag(&dir).expect("data");
    let fence = ProcessFence::for_data_with(&data, &no_parent).expect("fence");
    let tmp = data.tmp_dir().expect("tmp");
    for name in ["TEMP", "TMP"] {
        assert_eq!(value_of(&fence, name), Some(tmp.clone()));
    }
    #[cfg(unix)]
    assert_eq!(value_of(&fence, "TMPDIR"), Some(tmp.clone()));
    for (name, path) in fence.vars() {
        assert!(
            path.starts_with(&tmp),
            "{name} = {} escapes the bounded non-project tmp",
            path.display()
        );
    }
}

#[test]
fn fence_replaces_a_c_pointing_temp_and_leaves_path_alone() {
    let dir = scratch("ctemp");
    let project = ProjectDirs::open(&dir).expect("open");
    let fence = ProcessFence::for_project_with(&project, &c_parent).expect("fence");
    let temp = fence
        .vars()
        .iter()
        .find(|(n, _)| *n == "TEMP")
        .map(|(_, p)| p.clone())
        .expect("TEMP");
    assert_eq!(temp, project.tmp());
    assert!(fence.vars().iter().all(|(n, _)| *n != "PATH"));
    let cmd = fence.command("whatever");
    assert!(
        cmd.get_envs().all(|(n, _)| n != "PATH"),
        "fence must not touch PATH"
    );
}

#[test]
fn fence_keeps_toolchain_home_if_set() {
    let dir = scratch("keep");
    let project = ProjectDirs::open(&dir).expect("open");
    let mine = PathBuf::from(r"G:\rust\cargo");
    let parent = |name: &str| (name == "CARGO_HOME").then(|| mine.clone().into_os_string());
    let fence = ProcessFence::for_project_with(&project, &parent).expect("fence");
    let value = |n: &str| {
        fence
            .vars()
            .iter()
            .find(|(v, _)| *v == n)
            .map(|(_, p)| p.clone())
            .expect("var")
    };
    assert_eq!(value("CARGO_HOME"), mine);
    // The pair is kept together: the other half stays unset, not redirected.
    assert!(fence.vars().iter().all(|(n, _)| *n != "RUSTUP_HOME"));
    // The kept folder is not created inside the project.
    assert!(!project.tools().join("cargo").exists());
    // TEMP is never kept.
    assert!(!KEEP_IF_SET.contains(&"TEMP") && !KEEP_IF_SET.contains(&"TMP"));
    assert_eq!(value("TEMP"), project.tmp());
}

#[test]
fn fence_treats_an_empty_parent_value_as_unset() {
    let dir = scratch("empty");
    let project = ProjectDirs::open(&dir).expect("open");
    let fence =
        ProcessFence::for_project_with(&project, &|_| Some(OsString::new())).expect("fence");
    let cargo = fence
        .vars()
        .iter()
        .find(|(n, _)| *n == "CARGO_HOME")
        .expect("CARGO_HOME");
    assert!(cargo.1.starts_with(project.forge_dir()));
}

#[test]
fn fence_for_data_uses_the_data_folder() {
    let dir = scratch("data");
    let data = DataDir::from_flag(&dir).expect("data");
    let fence = ProcessFence::for_data_with(&data, &no_parent).expect("fence");
    for (name, path) in fence.vars() {
        assert!(path.starts_with(data.root()), "{name} outside data folder");
        assert!(path.is_dir());
    }
    let temp = fence
        .vars()
        .iter()
        .find(|(n, _)| *n == "TEMP")
        .map(|(_, p)| p.clone());
    assert_eq!(temp, Some(data.root().join("tmp")));
}

#[test]
fn fence_command_runs_in_the_fence_root() {
    let dir = scratch("cwd");
    let project = ProjectDirs::open(&dir).expect("open");
    let fence = ProcessFence::for_project_with(&project, &no_parent).expect("fence");
    let cmd = fence.command("whatever");
    assert_eq!(cmd.get_current_dir(), Some(project.root()));
}

#[test]
fn fenced_child_sees_fenced_env() {
    let dir = scratch("child");
    let project = ProjectDirs::open(&dir).expect("open");
    let fence = ProcessFence::for_project_with(&project, &no_parent).expect("fence");
    #[cfg(windows)]
    let output = fence.command("cmd").args(["/c", "set"]).output();
    #[cfg(not(windows))]
    let output = fence.command("env").output();
    let output = output.expect("run child");
    assert!(output.status.success());
    let text = String::from_utf8_lossy(&output.stdout).to_string();
    for (name, path) in fence.vars() {
        let want = format!("{name}={}", path.display());
        assert!(
            text.lines().any(|l| l.trim_end() == want),
            "child env is missing `{want}`"
        );
    }
}

fn value_of(fence: &ProcessFence, name: &str) -> Option<PathBuf> {
    fence
        .vars()
        .iter()
        .find(|(v, _)| *v == name)
        .map(|(_, p)| p.clone())
}

#[test]
fn fence_keeps_android_home_and_aligns_sdk_root() {
    let dir = scratch("android");
    let project = ProjectDirs::open(&dir).expect("open");
    let sdk = PathBuf::from(r"G:\android\sdk");
    let parent = |n: &str| (n == "ANDROID_HOME").then(|| sdk.clone().into_os_string());
    let fence = ProcessFence::for_project_with(&project, &parent).expect("fence");
    assert_eq!(value_of(&fence, "ANDROID_HOME"), Some(sdk.clone()));
    assert_eq!(value_of(&fence, "ANDROID_SDK_ROOT"), Some(sdk.clone()));
    let parent = |n: &str| (n == "ANDROID_SDK_ROOT").then(|| sdk.clone().into_os_string());
    let fence = ProcessFence::for_project_with(&project, &parent).expect("fence");
    assert_eq!(value_of(&fence, "ANDROID_HOME"), Some(sdk.clone()));
    // Neither set: both point at the project's sdk folder.
    let fence = ProcessFence::for_project_with(&project, &no_parent).expect("fence");
    let home = value_of(&fence, "ANDROID_HOME").expect("home");
    assert!(home.starts_with(project.forge_dir()));
    assert_eq!(value_of(&fence, "ANDROID_SDK_ROOT"), Some(home));
}

#[test]
fn fence_keeps_rustup_home_when_only_cargo_home_set() {
    let dir = scratch("rustup-pair");
    let project = ProjectDirs::open(&dir).expect("open");
    let parent = |n: &str| (n == "CARGO_HOME").then(|| OsString::from(r"G:\rust\cargo"));
    let fence = ProcessFence::for_project_with(&project, &parent).expect("fence");
    assert_eq!(
        value_of(&fence, "CARGO_HOME"),
        Some(PathBuf::from(r"G:\rust\cargo"))
    );
    assert_eq!(value_of(&fence, "RUSTUP_HOME"), None);
}

#[test]
fn fence_keeps_default_rustup_install_found_on_path() {
    let dir = scratch("rust-on-path");
    let project = ProjectDirs::open(&dir).expect("open");
    let bin = dir.join("fake-bin");
    std::fs::create_dir_all(&bin).expect("bin");
    let name = if cfg!(windows) { "cargo.exe" } else { "cargo" };
    std::fs::write(bin.join(name), b"").expect("fake cargo");
    let path = std::env::join_paths([&bin]).expect("join");
    let parent = |n: &str| (n == "PATH").then(|| path.clone());
    let fence = ProcessFence::for_project_with(&project, &parent).expect("fence");
    assert_eq!(value_of(&fence, "CARGO_HOME"), None);
    assert_eq!(value_of(&fence, "RUSTUP_HOME"), None);
    // No Rust anywhere: both redirected into the project.
    let fence = ProcessFence::for_project_with(&project, &no_parent).expect("fence");
    assert!(value_of(&fence, "CARGO_HOME").is_some());
    assert!(value_of(&fence, "RUSTUP_HOME").is_some());
}
