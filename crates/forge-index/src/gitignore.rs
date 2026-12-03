//! Repository `.gitignore` hygiene for CodeGraph's index folder.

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
    if ignores_codegraph(&existing) {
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
    std::fs::write(&path, next).map_err(|err| IndexError::io(&path, &err))?;
    Ok(true)
}

fn ignores_codegraph(bytes: &[u8]) -> bool {
    bytes.split(|byte| *byte == b'\n').any(|raw| {
        let line = raw.strip_suffix(b"\r").unwrap_or(raw);
        let line = trim_ascii(line);
        line == ENTRY || line == b"/.codegraph/" || line == b".codegraph"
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
