//! A fenced child never shows a console window, and neither do its console grandchildren.
//! Also bans `DETACHED_PROCESS` from the sources: a detached child has no console, so every
//! console grandchild would allocate a new visible one.
#![allow(clippy::expect_used)]

use std::path::{Path, PathBuf};

use forge_paths::fence::ProcessFence;
use forge_paths::project::ProjectDirs;

fn scratch(name: &str) -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("forge-console-{name}"));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("create scratch");
    dir
}

fn fence_in(dir: &Path) -> ProcessFence {
    let project = ProjectDirs::open(dir).expect("open");
    ProcessFence::for_project_with(&project, &|_| None).expect("fence")
}

fn probe() -> &'static str {
    env!("CARGO_BIN_EXE_forge-console-probe")
}

#[test]
fn probe_direct_child_console_is_not_visible() {
    let dir = scratch("direct");
    let out = dir.join("state.txt");
    let status = fence_in(&dir)
        .command(probe())
        .arg(&out)
        .status()
        .expect("run probe");
    assert!(status.success());
    let state = std::fs::read_to_string(&out).expect("probe output");
    assert!(
        state == "absent" || state == "hidden",
        "console was {state}"
    );
}

#[cfg(windows)]
#[test]
fn fenced_grandchild_console_is_not_visible() {
    let dir = scratch("grandchild");
    let out = dir.join("state.txt");
    let status = fence_in(&dir)
        .command("cmd")
        .args(["/c", probe()])
        .arg(&out)
        .status()
        .expect("run cmd");
    assert!(status.success());
    let state = std::fs::read_to_string(&out).expect("probe output");
    assert!(
        state == "absent" || state == "hidden",
        "console was {state}"
    );
}

#[cfg(unix)]
#[test]
fn fenced_grandchild_has_no_console() {
    let dir = scratch("grandchild-unix");
    let out = dir.join("state.txt");
    let status = fence_in(&dir)
        .command("sh")
        .args(["-c", &format!("\"{}\" \"{}\"", probe(), out.display())])
        .status()
        .expect("run sh");
    assert!(status.success());
    assert_eq!(std::fs::read_to_string(&out).expect("output"), "absent");
}

fn collect_rs(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(read) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in read.flatten() {
        let path = entry.path();
        if path.is_dir() {
            collect_rs(&path, out);
        } else if path.extension().is_some_and(|e| e == "rs") {
            out.push(path);
        }
    }
}

#[test]
fn no_source_uses_detached_process() {
    let crates = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("crates dir")
        .to_path_buf();
    let mut files = Vec::new();
    collect_rs(&crates, &mut files);
    assert!(
        !files.is_empty(),
        "no sources found under {}",
        crates.display()
    );
    let this = Path::new(file!())
        .file_name()
        .expect("file name")
        .to_os_string();
    let mut offenders = Vec::new();
    for file in files {
        if file.file_name() == Some(this.as_os_str()) {
            continue;
        }
        let text = std::fs::read_to_string(&file).expect("read source");
        let in_os_rs =
            file.ends_with("forge-paths/src/os.rs") || file.ends_with(r"forge-paths\src\os.rs");
        for (n, line) in text.lines().enumerate() {
            if !line.contains("DETACHED_PROCESS") {
                continue;
            }
            // os.rs may name it only to assert it is absent from its flags.
            let assertion = line.contains("const DETACHED_PROCESS")
                || line.contains("& DETACHED_PROCESS")
                || line.trim_start().starts_with("//");
            if in_os_rs && assertion {
                continue;
            }
            offenders.push(format!("{}:{}", file.display(), n + 1));
        }
    }
    assert!(offenders.is_empty(), "DETACHED_PROCESS used: {offenders:?}");
}
