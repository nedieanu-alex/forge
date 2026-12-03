//! Tests for data-folder resolution, pointer file, and IPC endpoint naming.
#![allow(clippy::expect_used)]

use std::path::{Path, PathBuf};

use forge_paths::resolve::{
    DataDirSource, POINTER_FILE_NAME, clear_pointer, confirm_c_folder, read_pointer_record,
    resolve_explicit, resolve_or_default, write_pointer,
};
use forge_paths::{DataDir, PathsError, pipe_name_for, socket_path_for};

fn scratch(name: &str) -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("forge-resolve-{name}"));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("create scratch");
    dir
}

fn pointer_text(exe: &Path) -> String {
    std::fs::read_to_string(exe.join(POINTER_FILE_NAME)).expect("read pointer")
}

#[test]
fn flag_beats_pointer_and_never_writes_it() {
    let base = scratch("flag");
    let exe = base.join("exe");
    std::fs::create_dir_all(&exe).expect("exe");
    let other = base.join("other");
    std::fs::create_dir_all(&other).expect("other");
    write_pointer(&exe, &DataDir::from_flag(&other).expect("dir")).expect("write");
    let before = pointer_text(&exe);

    let flag = base.join("flagged");
    let default = base.join("default");
    let got = resolve_or_default(Some(&flag), &exe, &default).expect("resolve");
    assert_eq!(got.source, DataDirSource::Flag);
    assert_eq!(got.dir.root(), flag.as_path());
    assert!(!got.needs_c_confirmation);
    assert_eq!(pointer_text(&exe), before);

    let exe2 = base.join("exe2");
    std::fs::create_dir_all(&exe2).expect("exe2");
    resolve_or_default(Some(&flag), &exe2, &default).expect("resolve");
    assert!(!exe2.join(POINTER_FILE_NAME).exists());
}

#[test]
fn pointer_is_used() {
    let base = scratch("pointer");
    let data = base.join("data");
    std::fs::create_dir_all(&data).expect("data");
    write_pointer(&base, &DataDir::from_flag(&data).expect("dir")).expect("write");
    let default = base.join("default");
    let got = resolve_or_default(None, &base, &default).expect("resolve");
    assert_eq!(got.source, DataDirSource::Pointer);
    assert_eq!(got.dir.root(), data.as_path());
    assert!(!got.needs_c_confirmation);
}

#[test]
fn pointer_is_written_atomically_without_tmp_left() {
    let base = scratch("atomic");
    let picked = base.join("p");
    write_pointer(&base, &DataDir::from_flag(&picked).expect("dir")).expect("write");
    assert!(!base.join(format!("{POINTER_FILE_NAME}.tmp")).exists());
    assert_eq!(pointer_text(&base).trim_end(), picked.display().to_string());
}

#[test]
fn confirm_and_clear_pointer_round_trip() {
    let base = scratch("confirm");
    let data = DataDir::from_flag(&base.join("d")).expect("dir");
    write_pointer(&base, &data).expect("write");
    assert!(
        !read_pointer_record(&base)
            .expect("r")
            .expect("some")
            .c_confirmed
    );
    confirm_c_folder(&base, &data).expect("confirm");
    let rec = read_pointer_record(&base).expect("r").expect("some");
    assert!(rec.c_confirmed);
    assert_eq!(rec.path, data.root());
    clear_pointer(&base).expect("clear");
    assert_eq!(read_pointer_record(&base).expect("r"), None);
    clear_pointer(&base).expect("clearing twice is fine");
}

/// A folder that exists on the system drive and that these tests only read (never create).
#[cfg(windows)]
fn system_drive_folder() -> PathBuf {
    PathBuf::from(std::env::var_os("SystemRoot").expect("SystemRoot"))
}

#[cfg(windows)]
#[test]
fn system_drive_pointer_needs_confirmation_once() {
    let base = scratch("cdrive");
    let sys = system_drive_folder();
    let data = DataDir::from_flag(&sys).expect("existing folder");
    write_pointer(&base, &data).expect("write");
    let default = base.join("default");
    let first = resolve_or_default(None, &base, &default).expect("r");
    assert!(first.needs_c_confirmation, "unconfirmed C: folder");

    confirm_c_folder(&base, &data).expect("confirm");
    let second = resolve_or_default(None, &base, &default).expect("r");
    assert!(!second.needs_c_confirmation, "asked only once");

    // the flag never needs confirmation
    let flagged = resolve_or_default(Some(&sys), &base, &default).expect("r");
    assert!(!flagged.needs_c_confirmation);
}

#[test]
fn default_data_dir_comes_from_the_platform_app_data_folder() {
    let base = forge_paths::os::local_app_data_dir().expect("platform app data");
    let got = forge_paths::resolve::default_data_dir().expect("default data dir");
    assert_eq!(got, base.join("Forge"));
    assert!(got.is_absolute());
    #[cfg(windows)]
    if let Some(local) = std::env::var_os("LOCALAPPDATA") {
        assert_eq!(base, PathBuf::from(local));
    }
    #[cfg(target_os = "macos")]
    assert!(
        base.ends_with(Path::new("Library").join("Application Support")),
        "{base:?}"
    );
}

#[test]
fn flag_and_pointer_still_override_default() {
    let base = scratch("override-default");
    let exe = base.join("exe");
    std::fs::create_dir_all(&exe).expect("exe");
    let default = base.join("default");
    let flagged = base.join("flagged");
    let got = resolve_or_default(Some(&flagged), &exe, &default).expect("flag resolves");
    assert_eq!(got.source, DataDirSource::Flag);
    assert_eq!(got.dir.root(), flagged.as_path());

    let pointed = base.join("pointed");
    write_pointer(&exe, &DataDir::from_flag(&pointed).expect("dir")).expect("write");
    let got = resolve_or_default(None, &exe, &default).expect("pointer resolves");
    assert_eq!(got.source, DataDirSource::Pointer);
    assert_eq!(got.dir.root(), pointed.as_path());
}

#[test]
fn no_flag_or_pointer_uses_the_default_without_writing_a_pointer() {
    let base = scratch("default");
    let default = base.join("default");
    let got = resolve_or_default(None, &base, &default).expect("default resolves");
    assert_eq!(got.source, DataDirSource::Default);
    assert_eq!(got.dir.root(), default.as_path());
    assert!(default.is_dir());
    assert!(!base.join(POINTER_FILE_NAME).exists());
}

#[test]
fn missing_or_garbage_pointer_falls_back_to_the_default() {
    for (name, write) in [("missing-pointer", false), ("garbage-pointer", true)] {
        let base = scratch(name);
        if write {
            std::fs::write(base.join(POINTER_FILE_NAME), "not/absolute\n").expect("write");
        }
        let default = base.join("default");
        let got = resolve_or_default(None, &base, &default).expect("default resolves");
        assert_eq!(got.source, DataDirSource::Default);
        assert_eq!(got.dir.root(), default.as_path());
    }
}

#[test]
fn explicit_resolution_has_no_default_fallback() {
    let base = scratch("explicit-none");
    assert_eq!(resolve_explicit(None, &base).expect("resolve"), None);
}

#[test]
fn pipe_name_is_stable_and_case_insensitive() {
    let a = pipe_name_for(Path::new(r"G:\Forge\Data"));
    assert_eq!(a, pipe_name_for(Path::new(r"G:\Forge\Data")));
    assert_eq!(a, pipe_name_for(Path::new(r"g:\forge\data")));
    assert_eq!(a, pipe_name_for(Path::new(r"G:\Forge\Data\")));
    assert_ne!(a, pipe_name_for(Path::new(r"G:\Forge\Other")));
    let hex = a.strip_prefix(r"\\.\pipe\forge-").expect("prefix");
    assert_eq!(hex.len(), 16);
    assert!(hex.chars().all(|c| c.is_ascii_hexdigit()));
}

#[test]
fn socket_path_over_limit_is_rejected() {
    let ok = socket_path_for(Path::new("/d")).expect("short");
    assert!(ok.ends_with("forge.sock"));
    let long = PathBuf::from("/".to_string() + &"a".repeat(120));
    assert!(matches!(
        socket_path_for(&long),
        Err(PathsError::SocketPathTooLong(_))
    ));
}

#[test]
fn data_dir_accessors_are_under_root() {
    let base = scratch("accessors");
    let data = DataDir::from_flag(&base).expect("dir");
    assert_eq!(data.db_path(), base.join("forge.db"));
    assert_eq!(data.token_path(), base.join("ipc").join("token"));
    assert_eq!(data.lock_path(), base.join("ipc").join("daemon.lock"));
    assert_eq!(data.installs_path(), base.join("installs.json"));
    for dir in [data.ipc_dir().expect("ipc"), data.tmp_dir().expect("tmp")] {
        assert!(dir.is_dir() && dir.starts_with(&base));
    }
    assert!(data.ipc_endpoint().is_ok());
}
