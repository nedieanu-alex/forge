//! Repository `.gitignore` hygiene for CodeGraph's index folder.

use std::ffi::OsString;
use std::io::{self, Write};
use std::sync::atomic::{AtomicU32, Ordering};

use forge_core::index::{IndexError, RepoRoot};

const ENTRY: &[u8] = b".codegraph/";

/// Ensure `.codegraph/` appears once in the repository's `.gitignore`. Existing bytes and
/// CRLF/LF style are preserved; only one missing entry is appended. Returns whether the file
/// changed. Repeating the call is a no-op.
pub fn ensure(root: &RepoRoot) -> Result<bool, IndexError> {
    let path = root.path().join(".gitignore");
    let existing = match std::fs::read(&path) {
        Ok(bytes) => bytes,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Vec::new(),
        Err(err) => return Err(IndexError::io(&path, &err)),
    };
    if ignores_codegraph(&existing) || negates_codegraph(&existing) {
        return Ok(false);
    }
    let newline = if existing.windows(2).any(|w| w == b"\r\n") {
        b"\r\n".as_slice()
    } else {
        b"\n".as_slice()
    };
    let mut next = existing.clone();
    if !next.is_empty() && !next.ends_with(b"\n") {
        next.extend_from_slice(newline);
    }
    next.extend_from_slice(ENTRY);
    next.extend_from_slice(newline);
    write_atomic(&path, &next).map_err(|err| IndexError::io(&path, &err))?;
    Ok(true)
}

static TEMP_COUNTER: AtomicU32 = AtomicU32::new(0);

fn temp_path(path: &std::path::Path) -> std::path::PathBuf {
    let sequence = TEMP_COUNTER.fetch_add(1, Ordering::SeqCst);
    let mut name = path
        .file_name()
        .map_or_else(|| OsString::from(".gitignore"), OsString::from);
    name.push(format!(".forge-tmp-{}-{sequence}", std::process::id()));
    path.with_file_name(name)
}

fn write_atomic(path: &std::path::Path, bytes: &[u8]) -> io::Result<()> {
    for _ in 0..100 {
        match write_atomic_at(path, &temp_path(path), bytes) {
            Err(err) if err.kind() == io::ErrorKind::AlreadyExists => {}
            result => return result,
        }
    }
    Err(io::Error::new(
        io::ErrorKind::AlreadyExists,
        "could not allocate a gitignore temporary file",
    ))
}

fn write_atomic_at(path: &std::path::Path, temp: &std::path::Path, bytes: &[u8]) -> io::Result<()> {
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(temp)?;
    let written = (|| {
        file.write_all(bytes)?;
        file.sync_all()
    })();
    drop(file);
    if let Err(err) = written {
        let _ = std::fs::remove_file(temp);
        return Err(err);
    }
    if let Err(err) = std::fs::rename(temp, path) {
        let _ = std::fs::remove_file(temp);
        return Err(err);
    }
    Ok(())
}

fn ignores_codegraph(bytes: &[u8]) -> bool {
    bytes.split(|byte| *byte == b'\n').any(|raw| {
        let line = raw.strip_suffix(b"\r").unwrap_or(raw);
        let line = trim_ascii(line);
        line == ENTRY || line == b"/.codegraph/" || line == b".codegraph"
    })
}

fn negates_codegraph(bytes: &[u8]) -> bool {
    bytes.split(|byte| *byte == b'\n').any(|raw| {
        let line = raw.strip_suffix(b"\r").unwrap_or(raw);
        let line = trim_ascii(line);
        let Some(pattern) = line.strip_prefix(b"!") else {
            return false;
        };
        pattern == ENTRY || pattern == b"/.codegraph/" || pattern == b".codegraph"
    })
}

fn trim_ascii(mut bytes: &[u8]) -> &[u8] {
    while bytes.first().is_some_and(u8::is_ascii_whitespace) {
        bytes = &bytes[1..];
    }
    while bytes.last().is_some_and(u8::is_ascii_whitespace) {
        bytes = &bytes[..bytes.len() - 1];
    }
    bytes
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gitignore_adds_codegraph_once() {
        let temp = tempfile::tempdir().expect("temp");
        let root = RepoRoot::new(temp.path()).expect("root");
        std::fs::write(temp.path().join(".gitignore"), "target/\r\n*.log").expect("write");
        assert!(ensure(&root).expect("first"));
        assert_eq!(
            std::fs::read(temp.path().join(".gitignore")).expect("read"),
            b"target/\r\n*.log\r\n.codegraph/\r\n"
        );
        assert!(!ensure(&root).expect("second"));
        assert_eq!(
            std::fs::read(temp.path().join(".gitignore")).expect("read again"),
            b"target/\r\n*.log\r\n.codegraph/\r\n"
        );
    }

    #[test]
    fn gitignore_respects_negation() {
        let temp = tempfile::tempdir().expect("temp");
        let root = RepoRoot::new(temp.path()).expect("root");
        let original = b"target/\n!.codegraph/\n";
        std::fs::write(temp.path().join(".gitignore"), original).expect("write");
        assert!(!ensure(&root).expect("ensure"));
        assert_eq!(
            std::fs::read(temp.path().join(".gitignore")).expect("read"),
            original
        );
    }

    #[test]
    fn gitignore_write_is_atomic() {
        let temp = tempfile::tempdir().expect("temp");
        let path = temp.path().join(".gitignore");
        let original = b"target/\n";
        std::fs::write(&path, original).expect("write");
        let blocked_temp = temp.path().join(".gitignore.blocked-tmp");
        std::fs::create_dir(&blocked_temp).expect("blocking temp directory");
        write_atomic_at(&path, &blocked_temp, b"target/\n.codegraph/\n")
            .expect_err("temp creation must fail");
        assert_eq!(std::fs::read(&path).expect("read"), original);
        assert!(blocked_temp.is_dir());
    }

    #[test]
    fn gitignore_create_uses_lf() {
        let temp = tempfile::tempdir().expect("temp");
        let root = RepoRoot::new(temp.path()).expect("root");
        assert!(ensure(&root).expect("ensure"));
        assert_eq!(
            std::fs::read(temp.path().join(".gitignore")).expect("read"),
            b".codegraph/\n"
        );
    }
}
