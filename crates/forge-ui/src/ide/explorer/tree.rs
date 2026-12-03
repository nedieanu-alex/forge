//! Explorer tree data: lazy directory listings, sorting, gitignore dimming and caps.

use std::fs;
use std::path::{Path, PathBuf};

use ignore::gitignore::{Gitignore, GitignoreBuilder};

use super::badges::GitBadge;

/// Entries shown before a directory offers "Show more". Scanning happens off-thread.
pub const DEFAULT_DIR_CAP: usize = 200;

/// A file or directory row in the Explorer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExplorerEntry {
    pub path: PathBuf,
    pub name: String,
    pub is_dir: bool,
    pub ignored: bool,
    pub badge: Option<GitBadge>,
}

/// One loaded directory.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DirListing {
    pub entries: Vec<ExplorerEntry>,
    pub total_entries: usize,
    pub error: Option<String>,
}

impl DirListing {
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty() && self.error.is_none()
    }
}

/// Build the root gitignore matcher. Nested ignore files are a later refinement of the
/// local adapter; the repository root file and `.git/info/exclude` cover the common case.
pub fn ignore_matcher(root: &Path) -> Gitignore {
    let mut builder = GitignoreBuilder::new(root);
    let _ = builder.add(root.join(".gitignore"));
    let _ = builder.add(root.join(".git").join("info").join("exclude"));
    match builder.build() {
        Ok(matcher) => matcher,
        Err(_) => Gitignore::empty(),
    }
}

fn ignored(matcher: &Gitignore, path: &Path, is_dir: bool) -> bool {
    matcher
        .matched_path_or_any_parents(path, is_dir)
        .is_ignore()
}

fn sort_key(entry: &ExplorerEntry) -> (bool, String) {
    (!entry.is_dir, entry.name.to_lowercase())
}

/// Read one directory, sort directories before files, dim ignored entries and cap the rows
/// shown before "Show more". I/O errors stay row data instead of panicking the UI.
pub fn scan_dir(root: &Path, dir: &Path, cap: usize) -> DirListing {
    let matcher = ignore_matcher(root);
    scan_dir_with_matcher(dir, cap, &matcher)
}

/// The injectable form of [`scan_dir`], used by tests and the poll worker.
pub fn scan_dir_with_matcher(dir: &Path, cap: usize, matcher: &Gitignore) -> DirListing {
    let read = match fs::read_dir(dir) {
        Ok(read) => read,
        Err(err) => {
            return DirListing {
                entries: Vec::new(),
                total_entries: 0,
                error: Some(err.to_string()),
            };
        }
    };
    let mut entries = Vec::new();
    for item in read.flatten() {
        let path = item.path();
        if item.file_name() == ".git" {
            continue;
        }
        let Ok(kind) = item.file_type() else {
            continue;
        };
        let is_dir = kind.is_dir();
        entries.push(ExplorerEntry {
            ignored: ignored(matcher, &path, is_dir),
            path,
            name: item.file_name().to_string_lossy().into_owned(),
            is_dir,
            badge: None,
        });
    }
    entries.sort_by_key(sort_key);
    let total_entries = entries.len();
    entries.truncate(cap);
    DirListing {
        entries,
        total_entries,
        error: None,
    }
}

/// Repository-relative path using `/`, matching porcelain-v2 keys on every OS.
pub fn relative_key(root: &Path, path: &Path) -> Option<String> {
    let rel = path.strip_prefix(root).ok()?;
    let mut parts = Vec::new();
    for component in rel.components() {
        parts.push(component.as_os_str().to_string_lossy());
    }
    Some(parts.join("/"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture_root(name: &str) -> PathBuf {
        let root =
            std::env::temp_dir().join(format!("forge-explorer-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).expect("fixture root");
        root
    }

    #[test]
    fn explorer_sorts_dirs_first_and_dims_ignored() {
        let root = fixture_root("sort");
        fs::create_dir_all(root.join("zeta")).expect("dir");
        fs::create_dir_all(root.join("alpha")).expect("dir");
        fs::write(root.join("b.rs"), "b").expect("file");
        fs::write(root.join("a.rs"), "a").expect("file");
        fs::write(root.join("build.log"), "ignored").expect("file");
        fs::write(root.join(".gitignore"), "*.log\n").expect("ignore");

        let listing = scan_dir(&root, &root, DEFAULT_DIR_CAP);
        let names: Vec<_> = listing.entries.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(
            names,
            ["alpha", "zeta", ".gitignore", "a.rs", "b.rs", "build.log"]
        );
        assert!(
            listing
                .entries
                .iter()
                .find(|e| e.name == "build.log")
                .expect("build.log")
                .ignored
        );
        assert!(
            listing
                .entries
                .iter()
                .filter(|e| e.name != "build.log")
                .all(|e| !e.ignored)
        );
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn huge_dirs_are_capped_for_show_more() {
        let root = fixture_root("cap");
        for n in 0..(DEFAULT_DIR_CAP + 20) {
            fs::write(root.join(format!("f{n:03}.txt")), "x").expect("file");
        }
        let listing = scan_dir(&root, &root, DEFAULT_DIR_CAP);
        assert_eq!(listing.entries.len(), DEFAULT_DIR_CAP);
        assert_eq!(listing.total_entries, DEFAULT_DIR_CAP + 20);
        let _ = fs::remove_dir_all(root);
    }
}
