//! Suite parsing. TOML is parsed at the boundary into typed benchmark data.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use toml_edit::{DocumentMut, Table};

use crate::BenchError;

/// A benchmark suite.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Suite {
    /// Repositories measured by the suite.
    pub repos: Vec<RepoSpec>,
    /// Tasks run against those repositories.
    pub tasks: Vec<Task>,
}

/// One repository in a suite.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RepoSpec {
    /// Stable repository name.
    pub name: String,
    /// Repository path, relative to the suite file unless absolute.
    pub path: PathBuf,
    /// Git URL for a real repository. Fixtures use `path` only.
    pub git: Option<String>,
    /// Pinned commit for a git repository.
    pub commit: Option<String>,
}

/// One benchmark task.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Task {
    /// Stable task id.
    pub id: String,
    /// Repository name.
    pub repo: String,
    /// Question, fix, feature or refactor.
    pub category: String,
    /// Prompt given to the engine.
    pub prompt: String,
    /// External tools the task needs. The fake engine skips any non-empty list.
    pub requires: Vec<String>,
    /// Correctness check.
    pub check: Check,
}

/// A correctness check.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Check {
    /// The answer must contain every `path:line` fact.
    Facts {
        /// Required facts.
        facts: Vec<FileLine>,
    },
    /// A command must exit successfully in the repository copy.
    Command {
        /// Program and arguments, never a shell invocation.
        argv: Vec<String>,
        /// Working directory below the repository copy.
        cwd: PathBuf,
    },
}

/// One `path:line` fact.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct FileLine {
    /// Repository-relative path with `/` separators.
    pub path: String,
    /// One-based line number.
    pub line: u32,
}

impl FileLine {
    /// Parse `path:line`.
    pub fn parse(raw: &str) -> Result<Self, BenchError> {
        let (path, line) = raw
            .rsplit_once(':')
            .ok_or_else(|| BenchError::Suite(format!("fact {raw:?} is not path:line")))?;
        if path.is_empty() || path.starts_with('/') || path.contains("..") {
            return Err(BenchError::Suite(format!(
                "fact path {path:?} is not repository-relative"
            )));
        }
        let line =
            line.parse::<u32>().ok().filter(|n| *n > 0).ok_or_else(|| {
                BenchError::Suite(format!("fact line in {raw:?} is not positive"))
            })?;
        Ok(FileLine {
            path: path.replace('\\', "/"),
            line,
        })
    }

    /// The canonical `path:line` text.
    pub fn text(&self) -> String {
        format!("{}:{}", self.path, self.line)
    }
}

impl Suite {
    /// Load a suite file.
    pub fn load(path: &Path) -> Result<Self, BenchError> {
        let text = std::fs::read_to_string(path).map_err(crate::io_error(path.to_path_buf()))?;
        Self::parse(&text)
    }

    /// Parse suite TOML.
    pub fn parse(text: &str) -> Result<Self, BenchError> {
        let doc = text
            .parse::<DocumentMut>()
            .map_err(|err| BenchError::Suite(format!("invalid TOML: {err}")))?;
        for (key, _) in doc.iter() {
            if !matches!(key, "repos" | "tasks") {
                return Err(BenchError::Suite(format!("unknown top-level key {key:?}")));
            }
        }
        let repos = tables(&doc, "repos")?
            .into_iter()
            .map(parse_repo)
            .collect::<Result<Vec<_>, _>>()?;
        let tasks = tables(&doc, "tasks")?
            .into_iter()
            .map(parse_task)
            .collect::<Result<Vec<_>, _>>()?;
        let suite = Suite { repos, tasks };
        suite.validate()?;
        Ok(suite)
    }

    fn validate(&self) -> Result<(), BenchError> {
        if self.repos.is_empty() {
            return Err(BenchError::Suite("suite has no repositories".to_string()));
        }
        if self.tasks.is_empty() {
            return Err(BenchError::Suite("suite has no tasks".to_string()));
        }
        let mut repos = BTreeSet::new();
        for repo in &self.repos {
            if repo.name.is_empty() || !repos.insert(repo.name.as_str()) {
                return Err(BenchError::Suite(format!(
                    "repository name {:?} is empty or repeated",
                    repo.name
                )));
            }
            if repo.path.as_os_str().is_empty() && repo.git.is_none() {
                return Err(BenchError::Suite(format!(
                    "repository {} has neither path nor git",
                    repo.name
                )));
            }
        }
        let mut ids = BTreeSet::new();
        for task in &self.tasks {
            if task.id.is_empty() || !ids.insert(task.id.as_str()) {
                return Err(BenchError::Suite(format!(
                    "task id {:?} is empty or repeated",
                    task.id
                )));
            }
            if !repos.contains(task.repo.as_str()) {
                return Err(BenchError::Suite(format!(
                    "task {} names unknown repository {}",
                    task.id, task.repo
                )));
            }
            if task.prompt.trim().is_empty() {
                return Err(BenchError::Suite(format!(
                    "task {} has an empty prompt",
                    task.id
                )));
            }
        }
        Ok(())
    }

    /// Serialize as suite TOML.
    pub fn to_toml(&self) -> String {
        let mut out = String::new();
        for repo in &self.repos {
            out.push_str("[[repos]]\n");
            push_string(&mut out, "name", &repo.name);
            push_string(&mut out, "path", &repo.path.to_string_lossy());
            if let Some(git) = &repo.git {
                push_string(&mut out, "git", git);
            }
            if let Some(commit) = &repo.commit {
                push_string(&mut out, "commit", commit);
            }
            out.push('\n');
        }
        for task in &self.tasks {
            out.push_str("[[tasks]]\n");
            push_string(&mut out, "id", &task.id);
            push_string(&mut out, "repo", &task.repo);
            push_string(&mut out, "category", &task.category);
            push_string(&mut out, "prompt", &task.prompt);
            push_array(&mut out, "requires", &task.requires);
            match &task.check {
                Check::Facts { facts } => {
                    let values: Vec<String> = facts.iter().map(FileLine::text).collect();
                    push_array(&mut out, "check_facts", &values);
                }
                Check::Command { argv, cwd } => {
                    push_array(&mut out, "check_command", argv);
                    push_string(&mut out, "check_cwd", &cwd.to_string_lossy());
                }
            }
            out.push('\n');
        }
        out
    }
}

fn tables<'a>(doc: &'a DocumentMut, key: &str) -> Result<Vec<&'a Table>, BenchError> {
    let Some(item) = doc.get(key) else {
        return Ok(Vec::new());
    };
    let Some(tables) = item.as_array_of_tables() else {
        return Err(BenchError::Suite(format!(
            "{key} must be an array of tables"
        )));
    };
    Ok(tables.iter().collect())
}

fn text(table: &Table, key: &str, required: bool) -> Result<Option<String>, BenchError> {
    match table.get(key) {
        Some(item) => item
            .as_str()
            .map(str::to_string)
            .map(Some)
            .ok_or_else(|| BenchError::Suite(format!("{key} must be a string"))),
        None if required => Err(BenchError::Suite(format!("missing required key {key}"))),
        None => Ok(None),
    }
}

fn string_list(table: &Table, key: &str) -> Result<Option<Vec<String>>, BenchError> {
    let Some(item) = table.get(key) else {
        return Ok(None);
    };
    let Some(array) = item.as_array() else {
        return Err(BenchError::Suite(format!("{key} must be a string array")));
    };
    let mut out = Vec::new();
    for value in array.iter() {
        let Some(text) = value.as_str() else {
            return Err(BenchError::Suite(format!("{key} must be a string array")));
        };
        out.push(text.to_string());
    }
    Ok(Some(out))
}

fn reject_unknown(table: &Table, allowed: &[&str], name: &str) -> Result<(), BenchError> {
    for (key, _) in table.iter() {
        if !allowed.contains(&key) {
            return Err(BenchError::Suite(format!("unknown key {key:?} in {name}")));
        }
    }
    Ok(())
}

fn parse_repo(table: &Table) -> Result<RepoSpec, BenchError> {
    reject_unknown(table, &["name", "path", "git", "commit"], "repos")?;
    Ok(RepoSpec {
        name: text(table, "name", true)?.unwrap_or_default(),
        path: PathBuf::from(text(table, "path", false)?.unwrap_or_default()),
        git: text(table, "git", false)?,
        commit: text(table, "commit", false)?,
    })
}

fn parse_task(table: &Table) -> Result<Task, BenchError> {
    reject_unknown(
        table,
        &[
            "id",
            "repo",
            "category",
            "prompt",
            "requires",
            "check_facts",
            "check_command",
            "check_cwd",
        ],
        "tasks",
    )?;
    let facts = string_list(table, "check_facts")?;
    let command = string_list(table, "check_command")?;
    let check = match (facts, command) {
        (Some(facts), None) if !facts.is_empty() => {
            let facts = facts
                .iter()
                .map(|fact| FileLine::parse(fact))
                .collect::<Result<Vec<_>, _>>()?;
            Check::Facts { facts }
        }
        (None, Some(argv)) if !argv.is_empty() => Check::Command {
            argv,
            cwd: PathBuf::from(text(table, "check_cwd", false)?.unwrap_or_else(|| ".".to_string())),
        },
        _ => {
            return Err(BenchError::Suite(
                "each task needs exactly one non-empty check_facts or check_command".to_string(),
            ));
        }
    };
    Ok(Task {
        id: text(table, "id", true)?.unwrap_or_default(),
        repo: text(table, "repo", true)?.unwrap_or_default(),
        category: text(table, "category", true)?.unwrap_or_default(),
        prompt: text(table, "prompt", true)?.unwrap_or_default(),
        requires: string_list(table, "requires")?.unwrap_or_default(),
        check,
    })
}

fn push_string(out: &mut String, key: &str, value: &str) {
    let encoded = serde_json::to_string(value).unwrap_or_else(|_| "\"\"".to_string());
    out.push_str(key);
    out.push_str(" = ");
    out.push_str(&encoded);
    out.push('\n');
}

fn push_array(out: &mut String, key: &str, values: &[String]) {
    let encoded = serde_json::to_string(values).unwrap_or_else(|_| "[]".to_string());
    out.push_str(key);
    out.push_str(" = ");
    out.push_str(&encoded);
    out.push('\n');
}
