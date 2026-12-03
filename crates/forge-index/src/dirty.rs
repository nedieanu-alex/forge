//! Repository dirtiness tracking. This is a stat/mtime fingerprint plus debounce policy;
//! no filesystem watcher or `notify` dependency is used.

use std::path::Path;
use std::time::{Duration, Instant, UNIX_EPOCH};

use forge_core::index::IndexError;

/// Cheap repository fingerprint. It intentionally treats all content bytes as opaque.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Fingerprint {
    files: u64,
    bytes: u64,
    newest_mtime_ms: u64,
    mtime_xor: u64,
}

impl Fingerprint {
    /// Empty-tree fingerprint.
    pub const EMPTY: Self = Fingerprint {
        files: 0,
        bytes: 0,
        newest_mtime_ms: 0,
        mtime_xor: 0,
    };
}

/// Scan a small, cheap fingerprint. Metadata errors for individual files are ignored because
/// the next poll or explicit sync remains the convergence mechanism.
pub fn fingerprint(root: &Path) -> Result<Fingerprint, IndexError> {
    fn walk(dir: &Path, fp: &mut Fingerprint, depth: u32) {
        if depth > 64 {
            return;
        }
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten() {
            let name = entry.file_name();
            if matches!(
                name.to_str(),
                Some(".git" | ".codegraph" | ".forge" | "target" | "node_modules")
            ) {
                continue;
            }
            let Ok(meta) = entry.metadata() else {
                continue;
            };
            if meta.is_dir() {
                walk(&entry.path(), fp, depth + 1);
            } else if meta.is_file() {
                fp.files = fp.files.saturating_add(1);
                fp.bytes = fp.bytes.wrapping_add(meta.len());
                let ms = meta
                    .modified()
                    .ok()
                    .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                    .map(|d| d.as_millis() as u64)
                    .unwrap_or(0);
                fp.newest_mtime_ms = fp.newest_mtime_ms.max(ms);
                fp.mtime_xor ^= ms.rotate_left((fp.files % 63) as u32);
            }
        }
    }
    let mut fp = Fingerprint::EMPTY;
    if !root.is_dir() {
        return Err(IndexError::Refused(
            "project root is not a directory".into(),
        ));
    }
    walk(root, &mut fp, 0);
    Ok(fp)
}

/// Quiet-period/capped debounce. Repeated changes settle `quiet` after the last one, but never
/// later than `cap` after the first one.
#[derive(Debug, Clone)]
pub struct Debounce {
    quiet: Duration,
    cap: Duration,
    first: Option<Instant>,
    last: Option<Instant>,
}

impl Debounce {
    /// Create policy with no observed change.
    pub fn new(quiet: Duration, cap: Duration) -> Self {
        Debounce {
            quiet,
            cap,
            first: None,
            last: None,
        }
    }

    /// Record one change at `now`.
    pub fn changed(&mut self, now: Instant) {
        self.first.get_or_insert(now);
        self.last = Some(now);
    }

    /// Whether the debounce is due at `now`.
    pub fn due(&self, now: Instant) -> bool {
        match (self.first, self.last) {
            (Some(first), Some(last)) => {
                now.duration_since(last) >= self.quiet || now.duration_since(first) >= self.cap
            }
            _ => false,
        }
    }

    /// Clear after work has been queued or completed.
    pub fn clear(&mut self) {
        self.first = None;
        self.last = None;
    }

    /// Whether a change is pending.
    pub fn pending(&self) -> bool {
        self.first.is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn debounce_settles_after_quiet_and_caps_at_30s() {
        let start = Instant::now();
        let mut debounce = Debounce::new(Duration::from_secs(2), Duration::from_secs(30));
        debounce.changed(start);
        assert!(!debounce.due(start + Duration::from_millis(1999)));
        assert!(debounce.due(start + Duration::from_secs(2)));
        let mut busy = Debounce::new(Duration::from_secs(2), Duration::from_secs(30));
        for n in 0..29 {
            busy.changed(start + Duration::from_secs(n));
        }
        assert!(!busy.due(start + Duration::from_secs(29)));
        busy.changed(start + Duration::from_secs(29));
        assert!(busy.due(start + Duration::from_secs(30)));
    }

    #[test]
    fn fingerprint_changes_when_a_file_changes() {
        let temp = tempfile::tempdir().expect("temp");
        let file = temp.path().join("a.txt");
        std::fs::write(&file, "one").expect("write");
        let first = fingerprint(temp.path()).expect("fp");
        std::fs::write(&file, "one longer").expect("write");
        let second = fingerprint(temp.path()).expect("fp");
        assert_ne!(first, second);
    }
}
