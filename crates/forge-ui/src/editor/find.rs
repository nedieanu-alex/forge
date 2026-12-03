//! Find and replace over normalized document text.

use std::ops::Range;

use regex::Regex;
use thiserror::Error;

use crate::editor::document::{Document, EditError};

/// Matching options shown by the find bar toggles.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct FindOptions {
    /// Case-sensitive matching.
    pub case_sensitive: bool,
    /// Interpret the query as a regex.
    pub regex: bool,
    /// Whole-word matching.
    pub whole_word: bool,
}

/// Find/replace errors surfaced in the find bar.
#[derive(Debug, Error)]
pub enum FindError {
    /// Invalid regex.
    #[error("invalid regex: {0}")]
    Regex(#[from] regex::Error),
    /// The document refused the edit.
    #[error("{0}")]
    Edit(#[from] EditError),
}

fn compile(pattern: &str, options: FindOptions) -> Result<Regex, regex::Error> {
    let mut body = if options.regex {
        pattern.to_owned()
    } else {
        regex::escape(pattern)
    };
    if options.whole_word {
        body = format!(r"\b(?:{body})\b");
    }
    regex::RegexBuilder::new(&body)
        .case_insensitive(!options.case_sensitive)
        .build()
}

/// Byte ranges of all matches in `text`.
pub fn find_matches(
    text: &str,
    pattern: &str,
    options: FindOptions,
) -> Result<Vec<Range<usize>>, regex::Error> {
    if pattern.is_empty() {
        return Ok(Vec::new());
    }
    let regex = compile(pattern, options)?;
    Ok(regex.find_iter(text).map(|m| m.range()).collect())
}

/// Replace every match as one undoable document edit. Regex replacements support
/// capture expansion; literal replacements treat `$` as text.
pub fn replace_all(
    document: &mut Document,
    pattern: &str,
    replacement: &str,
    options: FindOptions,
) -> Result<usize, FindError> {
    if pattern.is_empty() {
        return Ok(0);
    }
    let text = document.text();
    let regex = compile(pattern, options)?;
    let count = regex.find_iter(&text).count();
    if count == 0 {
        return Ok(0);
    }
    let replaced = if options.regex {
        regex.replace_all(&text, replacement).into_owned()
    } else {
        regex
            .replace_all(&text, regex::NoExpand(replacement))
            .into_owned()
    };
    document.replace_all(&replaced)?;
    Ok(count)
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct FindCacheKey {
    revision: u64,
    query: String,
    options: FindOptions,
}

/// Editable find-bar state owned by one editor.
#[derive(Debug, Default)]
pub struct FindState {
    /// Whether the bar is open.
    pub open: bool,
    /// Whether the replace row is visible.
    pub replace_open: bool,
    /// Query text.
    pub query: String,
    /// Replacement text.
    pub replacement: String,
    /// Match options.
    pub options: FindOptions,
    /// Current match index, zero-based.
    pub current: usize,
    cache_key: Option<FindCacheKey>,
    matches: Vec<Range<usize>>,
    recomputations: usize,
}

impl FindState {
    /// Cached matches for the current query and document state. The whole document is
    /// scanned only when its monotonic change revision, the query, or the options change.
    pub(crate) fn cached_matches(&mut self, document: &Document) -> &[Range<usize>] {
        let key = FindCacheKey {
            revision: document.change_revision(),
            query: self.query.clone(),
            options: self.options,
        };
        if self.cache_key.as_ref() != Some(&key) {
            self.matches = if self.query.is_empty() {
                Vec::new()
            } else {
                find_matches(&document.text(), &self.query, self.options).unwrap_or_default()
            };
            self.cache_key = Some(key);
            self.recomputations += 1;
        }
        &self.matches
    }

    /// Number of times the match set has been recomputed. Performance regression tests
    /// use this to prove frames do not rescan unchanged documents.
    pub fn recomputations(&self) -> usize {
        self.recomputations
    }
}
