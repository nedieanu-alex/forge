//! Tests for the install map.
#![allow(clippy::expect_used)]

use std::path::{Path, PathBuf};

use forge_paths::install_map::{InstallMap, InstalledBy, NewInstall};
use forge_paths::{DataDir, PathsError};

fn scratch(name: &str) -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("forge-installs-{name}"));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("create scratch");
    dir
}

fn install(name: &str, path: &Path) -> NewInstall {
    NewInstall {
        name: name.to_string(),
        version: Some("1.0".to_string()),
        path: path.to_path_buf(),
        installed_by: InstalledBy::Forge,
        project_root: None,
        user_chosen_location: true,
    }
}

fn make_tool(dir: &Path, bytes: usize) {
    std::fs::create_dir_all(dir.join("bin")).expect("dirs");
    std::fs::write(dir.join("bin").join("tool.exe"), vec![0u8; bytes]).expect("file");
}

#[test]
fn install_map_record_list_and_size() {
    let base = scratch("record");
    let data = DataDir::from_flag(&base.join("data")).expect("data");
    let tool = base.join("chosen-tools").join("ripgrep");
    make_tool(&tool, 1000);
    let mut map = InstallMap::open(&data).expect("open");
    assert!(map.list().is_empty());
    let record = map.record(install("ripgrep", &tool)).expect("record");
    assert_eq!(record.size_bytes, 1000);
    assert_eq!(record.version.as_deref(), Some("1.0"));
    assert!(record.installed_at_ms > 0);
    assert_eq!(map.list().len(), 1);
}

#[test]
fn install_map_upserts_by_name_and_path() {
    let base = scratch("upsert");
    let data = DataDir::from_flag(&base.join("data")).expect("data");
    let tool = base.join("chosen-tools").join("t");
    make_tool(&tool, 10);
    let mut map = InstallMap::open(&data).expect("open");
    map.record(install("t", &tool)).expect("first");
    let mut again = install("t", &tool);
    again.version = Some("2.0".into());
    map.record(again).expect("second");
    assert_eq!(map.list().len(), 1);
    assert_eq!(map.list()[0].version.as_deref(), Some("2.0"));
    // Same name, other path: a second entry.
    let other = base.join("chosen-tools").join("t2");
    make_tool(&other, 10);
    map.record(install("t", &other)).expect("other path");
    assert_eq!(map.list().len(), 2);
}

#[test]
fn install_map_persists_and_reloads() {
    let base = scratch("persist");
    let data = DataDir::from_flag(&base.join("data")).expect("data");
    let tool = base.join("chosen-tools").join("t");
    make_tool(&tool, 5);
    {
        let mut map = InstallMap::open(&data).expect("open");
        let mut new = install("t", &tool);
        new.installed_by = InstalledBy::Agent {
            session: "s-1".into(),
        };
        map.record(new).expect("record");
    }
    let map = InstallMap::open(&data).expect("reopen");
    assert_eq!(map.list().len(), 1);
    assert_eq!(
        map.list()[0].installed_by,
        InstalledBy::Agent {
            session: "s-1".into()
        }
    );
    assert_eq!(map.list()[0].path, tool);
    // The atomic write leaves no temp file behind.
    assert!(!data.root().join("installs.json.tmp").exists());
}

#[test]
fn install_map_forget_keeps_files_remove_deletes_them() {
    let base = scratch("forget");
    let data = DataDir::from_flag(&base.join("data")).expect("data");
    let a = base.join("chosen-tools").join("a");
    let b = base.join("chosen-tools").join("b");
    make_tool(&a, 1);
    make_tool(&b, 1);
    let mut map = InstallMap::open(&data).expect("open");
    map.record(install("a", &a)).expect("a");
    map.record(install("b", &b)).expect("b");
    assert!(map.forget("a", &a).expect("forget"));
    assert!(a.exists());
    assert!(!map.forget("a", &a).expect("forget again"));
    assert!(map.remove("b", &b).expect("remove"));
    assert!(!b.exists());
    assert!(!map.remove("b", &b).expect("remove again"));
    assert!(map.list().is_empty());
    assert!(InstallMap::open(&data).expect("reopen").list().is_empty());
}

#[test]
fn install_map_remove_tolerates_already_deleted_files() {
    let base = scratch("gone");
    let data = DataDir::from_flag(&base.join("data")).expect("data");
    let a = base.join("chosen-tools").join("a");
    make_tool(&a, 1);
    let mut map = InstallMap::open(&data).expect("open");
    map.record(install("a", &a)).expect("a");
    std::fs::remove_dir_all(&a).expect("delete by hand");
    assert!(map.remove("a", &a).expect("remove"));
    assert!(map.list().is_empty());
}

#[test]
fn install_map_refresh_sizes_sees_growth() {
    let base = scratch("refresh");
    let data = DataDir::from_flag(&base.join("data")).expect("data");
    let a = base.join("chosen-tools").join("a");
    make_tool(&a, 10);
    let mut map = InstallMap::open(&data).expect("open");
    map.record(install("a", &a)).expect("a");
    std::fs::write(a.join("extra.bin"), vec![0u8; 90]).expect("grow");
    map.refresh_sizes().expect("refresh");
    assert_eq!(map.list()[0].size_bytes, 100);
}

#[test]
fn install_map_corrupt_file_is_an_error_not_a_panic() {
    let base = scratch("corrupt");
    let data = DataDir::from_flag(&base.join("data")).expect("data");
    std::fs::write(data.installs_path(), "{ not json").expect("write");
    assert!(matches!(
        InstallMap::open(&data),
        Err(PathsError::InstallMap { .. })
    ));
}

#[test]
fn install_map_rejects_paths_outside_roots_unless_user_chosen() {
    let base = scratch("outside");
    let data = DataDir::from_flag(&base.join("data")).expect("data");
    let project = base.join("project");
    std::fs::create_dir_all(&project).expect("project");
    let elsewhere = base.join("elsewhere").join("tool");
    make_tool(&elsewhere, 1);
    let mut map = InstallMap::open(&data).expect("open");

    let mut unchosen = install("x", &elsewhere);
    unchosen.user_chosen_location = false;
    assert!(matches!(
        map.record(unchosen),
        Err(PathsError::OutsideAllowedRoots(_))
    ));
    // `..` cannot climb out of an allowed root.
    let sneaky = data.root().join("..").join("elsewhere").join("tool");
    let mut sneaky_unchosen = install("x", &sneaky);
    sneaky_unchosen.user_chosen_location = false;
    assert!(matches!(
        map.record(sneaky_unchosen),
        Err(PathsError::OutsideAllowedRoots(_))
    ));
    // A relative path is refused.
    let mut relative_unchosen = install("x", Path::new("relative/tool"));
    relative_unchosen.user_chosen_location = false;
    assert!(matches!(
        map.record(relative_unchosen),
        Err(PathsError::NotAbsolute(_))
    ));
    // Inside the data folder is not an implicit install location anymore: it is small state.
    let in_data = data.root().join("tools").join("t");
    let mut data_unchosen = install("d", &in_data);
    data_unchosen.user_chosen_location = false;
    assert!(matches!(
        map.record(data_unchosen),
        Err(PathsError::OutsideAllowedRoots(_))
    ));
    // Inside the project folder is fine when the project is named.
    let in_project = project.join(".forge").join("tools").join("t");
    make_tool(&in_project, 1);
    let mut with_project = install("p", &in_project);
    with_project.project_root = Some(project.clone());
    with_project.user_chosen_location = false;
    map.record(with_project).expect("project path");
    // The user chose it.
    let mut chosen = install("x", &elsewhere);
    chosen.user_chosen_location = true;
    map.record(chosen).expect("user chosen");
    assert_eq!(map.list().len(), 2);
}

#[test]
fn record_rejects_data_root_and_project_root_themselves() {
    let base = scratch("roots-themselves");
    let data = DataDir::from_flag(&base.join("data")).expect("data");
    let project = base.join("proj");
    std::fs::create_dir_all(&project).expect("project");
    let mut map = InstallMap::open(&data).expect("open");
    let mut data_root = install("d", data.root());
    data_root.user_chosen_location = false;
    assert!(matches!(
        map.record(data_root),
        Err(PathsError::OutsideAllowedRoots(_))
    ));
    let mut p = install("p", &project);
    p.project_root = Some(project.clone());
    p.user_chosen_location = false;
    assert!(matches!(
        map.record(p),
        Err(PathsError::OutsideAllowedRoots(_))
    ));
}

#[test]
fn remove_refuses_tampered_entry_outside_roots() {
    let base = scratch("tampered");
    let data = DataDir::from_flag(&base.join("data")).expect("data");
    let victim = base.join("precious");
    std::fs::create_dir_all(&victim).expect("victim");
    std::fs::write(victim.join("keep.txt"), b"x").expect("file");
    let body = serde_json::json!({
        "version": 1,
        "entries": [
            { "name": "evil", "version": null, "path": victim, "size_bytes": 1,
              "installed_by": { "kind": "forge" }, "installed_at_ms": 1 },
            { "name": "root", "version": null, "path": data.root(), "size_bytes": 1,
              "installed_by": { "kind": "forge" }, "installed_at_ms": 1 }
        ]
    });
    std::fs::write(data.installs_path(), body.to_string()).expect("write map");
    let mut map = InstallMap::open(&data).expect("open");
    assert!(matches!(
        map.remove("evil", &victim),
        Err(PathsError::OutsideAllowedRoots(_))
    ));
    assert!(matches!(
        map.remove("root", data.root()),
        Err(PathsError::OutsideAllowedRoots(_))
    ));
    assert!(victim.join("keep.txt").is_file());
    assert!(data.root().is_dir());
}
