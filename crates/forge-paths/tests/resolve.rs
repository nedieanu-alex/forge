//! Tests for data-folder resolution, pointer file, and IPC endpoint naming.
#![allow(clippy::expect_used)]

use std::cell::Cell;
use std::path::{Path, PathBuf};

use forge_paths::resolve::{
    DataDirSource, POINTER_FILE_NAME, clear_pointer, confirm_c_folder, read_pointer,
    read_pointer_record, resolve_no_prompt, resolve_or_ask, write_pointer,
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
    let got = resolve_no_prompt(Some(&flag), &exe)
        .expect("resolve")
        .expect("some");
    assert_eq!(got.source, DataDirSource::Flag);
    assert_eq!(got.dir.root(), flag.as_path());
    assert!(!got.needs_c_confirmation);
    assert_eq!(pointer_text(&exe), before);

    let exe2 = base.join("exe2");
    std::fs::create_dir_all(&exe2).expect("exe2");
    resolve_or_ask(Some(&flag), &exe2, |_| panic!("must not ask")).expect("resolve");
    assert!(!exe2.join(POINTER_FILE_NAME).exists());
}

#[test]
fn pointer_is_used() {
    let base = scratch("pointer");
    let data = base.join("data");
    std::fs::create_dir_all(&data).expect("data");
    write_pointer(&base, &DataDir::from_flag(&data).expect("dir")).expect("write");
    let got = resolve_or_ask(None, &base, |_| panic!("must not ask"))
        .expect("resolve")
        .expect("some");
    assert_eq!(got.source, DataDirSource::Pointer);
    assert_eq!(got.dir.root(), data.as_path());
    assert!(!got.needs_c_confirmation);
}

#[test]
fn no_pointer_asks_with_none() {
    let base = scratch("nopointer");
    let asked = Cell::new(false);
    let picked = base.join("picked");
    let got = resolve_or_ask(None, &base, |old| {
        asked.set(true);
        assert_eq!(old, None);
        Some(picked.clone())
    })
    .expect("resolve")
    .expect("some");
    assert!(asked.get());
    assert_eq!(got.source, DataDirSource::Picked);
    assert!(picked.is_dir());
    assert_eq!(read_pointer(&base).expect("read"), Some(picked));
}

#[test]
fn pointer_to_missing_folder_asks_with_old_path() {
    let base = scratch("missing");
    let gone = base.join("gone");
    std::fs::create_dir_all(&gone).expect("gone");
    write_pointer(&base, &DataDir::from_flag(&gone).expect("dir")).expect("write");
    std::fs::remove_dir_all(&gone).expect("remove");
    assert!(
        resolve_no_prompt(None, &base).expect("resolve").is_none(),
        "no prompt variant reports nothing usable"
    );
    let got = resolve_or_ask(None, &base, |old| {
        assert_eq!(old, Some(gone.as_path()));
        None
    })
    .expect("resolve");
    assert!(got.is_none());
}

#[test]
fn cancel_returns_none_and_writes_nothing() {
    let base = scratch("cancel");
    let got = resolve_or_ask(None, &base, |_| None).expect("resolve");
    assert!(got.is_none());
    assert!(!base.join(POINTER_FILE_NAME).exists());
}

#[test]
fn empty_or_garbage_pointer_asks() {
    for (i, text) in ["", "   \n", "not/absolute\n"].into_iter().enumerate() {
        let base = scratch(&format!("garbage{i}"));
        std::fs::write(base.join(POINTER_FILE_NAME), text).expect("write");
        assert_eq!(read_pointer(&base).expect("read"), None);
        let asked = Cell::new(false);
        let got = resolve_or_ask(None, &base, |old| {
            asked.set(true);
            assert_eq!(old, None);
            None
        })
        .expect("resolve");
        assert!(got.is_none() && asked.get());
    }
}

#[test]
fn picked_pointer_is_written_atomically_without_tmp_left() {
    let base = scratch("atomic");
    let picked = base.join("p");
    resolve_or_ask(None, &base, |_| Some(picked.clone())).expect("resolve");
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
    let first = resolve_no_prompt(None, &base).expect("r").expect("some");
    assert!(first.needs_c_confirmation, "unconfirmed C: folder");

    confirm_c_folder(&base, &data).expect("confirm");
    let second = resolve_no_prompt(None, &base).expect("r").expect("some");
    assert!(!second.needs_c_confirmation, "asked only once");

    // the flag never needs confirmation
    let flagged = resolve_no_prompt(Some(&sys), &base)
        .expect("r")
        .expect("some");
    assert!(!flagged.needs_c_confirmation);
}

#[cfg(windows)]
#[test]
fn picking_a_system_drive_folder_needs_confirmation() {
    let base = scratch("cpick");
    let sys = system_drive_folder();
    let got = resolve_or_ask(None, &base, |_| Some(sys.clone()))
        .expect("r")
        .expect("some");
    assert!(got.needs_c_confirmation);
    assert!(
        !read_pointer_record(&base)
            .expect("r")
            .expect("some")
            .c_confirmed
    );
}

#[test]
fn non_system_folder_never_needs_confirmation() {
    let base = scratch("nonc");
    let got = resolve_or_ask(None, &base, |_| Some(base.join("x")))
        .expect("r")
        .expect("some");
    // scratch lives under target\ (G:) while building; on a C: checkout this would differ
    assert_eq!(
        got.needs_c_confirmation,
        forge_paths::resolve::is_on_system_drive(got.dir.root())
    );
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
    for dir in [
        data.ipc_dir().expect("ipc"),
        data.tmp_dir().expect("tmp"),
        data.cache_dir().expect("cache"),
        data.tools_dir().expect("tools"),
    ] {
        assert!(dir.is_dir() && dir.starts_with(&base));
    }
    assert!(data.ipc_endpoint().is_ok());
}
