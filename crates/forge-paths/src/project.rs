//! The `.forge/` folder inside a project: tools, caches and temp files an agent working on
//! the project may create. Everything here stays inside the project.

use std::path::{Path, PathBuf};

use crate::PathsError;

const FORGE_DIR: &str = ".forge";
const SUB_DIRS: [&str; 7] = [
    "tools",
    "cache",
    "tmp",
    "browser",
    "android",
    "index",
    "worktrees",
];

/// A project folder and the `.forge/` layout inside it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectDirs {
    root: PathBuf,
}

impl ProjectDirs {
    /// Open a project folder. It must exist and be a folder; the path is made absolute.
    pub fn open(root: &Path) -> Result<Self, PathsError> {
        let absolute = if root.is_absolute() {
            root.to_path_buf()
        } else {
            std::env::current_dir()
                .map_err(PathsError::CurrentDir)?
                .join(root)
        };
        if !absolute.is_dir() {
            return Err(PathsError::NotADirectory(absolute));
        }
        Ok(ProjectDirs { root: absolute })
    }

    /// Create `.forge/*` and `.forge/.gitignore` (`*`). Safe to call again; an existing
    /// `.gitignore` is left alone. The project's own `.gitignore` is never touched.
    pub fn ensure(&self) -> Result<(), PathsError> {
        let forge = self.forge_dir();
        create_dir(&forge)?;
        for name in SUB_DIRS {
            create_dir(&forge.join(name))?;
        }
        let ignore = forge.join(".gitignore");
        if !ignore.exists() {
            std::fs::write(&ignore, "*\n").map_err(|source| PathsError::Io {
                path: ignore,
                source,
            })?;
        }
        Ok(())
    }

    /// The project folder.
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// `<root>/.forge`.
    pub fn forge_dir(&self) -> PathBuf {
        self.root.join(FORGE_DIR)
    }

    /// `<root>/.forge/tools`.
    pub fn tools(&self) -> PathBuf {
        self.forge_dir().join("tools")
    }

    /// `<root>/.forge/cache`.
    pub fn cache(&self) -> PathBuf {
        self.forge_dir().join("cache")
    }

    /// `<root>/.forge/tmp`.
    pub fn tmp(&self) -> PathBuf {
        self.forge_dir().join("tmp")
    }

    /// `<root>/.forge/browser`.
    pub fn browser(&self) -> PathBuf {
        self.forge_dir().join("browser")
    }

    /// `<root>/.forge/android`.
    pub fn android(&self) -> PathBuf {
        self.forge_dir().join("android")
    }

    /// `<root>/.forge/index`.
    pub fn index(&self) -> PathBuf {
        self.forge_dir().join("index")
    }

    /// `<root>/.forge/worktrees`.
    pub fn worktrees(&self) -> PathBuf {
        self.forge_dir().join("worktrees")
    }

    /// `<root>/.forge/worktrees/<slug>`.
    pub fn head_worktree(&self, slug: &str) -> PathBuf {
        self.worktrees().join(slug)
    }

    /// `<root>/.forge/worktrees/<slug>.scratch`.
    pub fn head_scratch(&self, slug: &str) -> PathBuf {
        self.worktrees().join(format!("{slug}.scratch"))
    }
}

fn create_dir(dir: &Path) -> Result<(), PathsError> {
    if dir.exists() && !dir.is_dir() {
        return Err(PathsError::NotADirectory(dir.to_path_buf()));
    }
    std::fs::create_dir_all(dir).map_err(|source| PathsError::Create {
        path: dir.to_path_buf(),
        source,
    })
}
