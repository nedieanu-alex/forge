//! Stateful editor model: document plus cursor, selection, background jobs and bases.

use std::path::Path;

use unicode_segmentation::UnicodeSegmentation;

use crate::editor::document::{Document, EditError, OpenError, SaveError, SaveMode, SaveOutcome};
use crate::editor::find::FindState;
use crate::editor::gutter::GutterMarks;
use crate::editor::jobs::{GutterJob, HighlightJob};
use crate::syntax::{HighlightedCode, language_for_path};

/// One editor buffer and its interaction state.
pub struct Editor {
    document: Document,
    cursor: usize,
    selection_anchor: Option<usize>,
    pub(crate) drag_anchor: Option<usize>,
    pub(crate) x_scroll_chars: usize,
    highlight: HighlightJob,
    gutter: GutterJob,
    agent_base: Option<String>,
    agent_result_base: Option<String>,
    user_base: Option<String>,
    /// Find UI state.
    pub find: FindState,
}

impl Editor {
    /// Open a file as an editor buffer.
    pub fn open(path: impl AsRef<Path>) -> Result<Self, OpenError> {
        let document = Document::open(path)?;
        Ok(Self::from_document(document))
    }

    /// Build an editor around an existing document.
    pub fn from_document(document: Document) -> Self {
        let language = language_for_path(document.path());
        let initial = document.text();
        let gutter = GutterJob::new();
        gutter.bump_base();
        Self {
            highlight: HighlightJob::new(language),
            gutter,
            document,
            cursor: 0,
            selection_anchor: None,
            drag_anchor: None,
            x_scroll_chars: 0,
            agent_base: None,
            agent_result_base: None,
            user_base: Some(initial),
            find: FindState::default(),
        }
    }

    /// Build an in-memory editor, useful for tests and new files.
    pub fn from_text(path: impl AsRef<Path>, text: &str) -> Self {
        Self::from_document(Document::from_text(path, text))
    }

    /// Document model.
    pub fn document(&self) -> &Document {
        &self.document
    }

    /// Mutable document model. Prefer the editing methods on `Editor` so cursor state
    /// stays coherent.
    pub fn document_mut(&mut self) -> &mut Document {
        &mut self.document
    }

    /// Number of cached matches for the open find query. The cache is keyed by the
    /// document's monotonic change revision, query, and options.
    pub fn find_match_count(&mut self) -> usize {
        let document = &self.document;
        self.find.cached_matches(document).len()
    }

    /// Cursor char index.
    pub fn cursor(&self) -> usize {
        self.cursor
    }

    /// Ordered selection range in char indices, if one exists.
    pub fn selection_range(&self) -> Option<(usize, usize)> {
        let anchor = self.selection_anchor?;
        (anchor != self.cursor).then(|| (anchor.min(self.cursor), anchor.max(self.cursor)))
    }

    /// Selected text.
    pub fn selected_text(&self) -> String {
        self.selection_range()
            .map(|(start, end)| self.document.slice_chars(start, end))
            .unwrap_or_default()
    }

    /// Set the cursor, optionally extending the selection.
    pub fn set_cursor(&mut self, cursor: usize, extend_selection: bool) {
        let cursor = cursor.min(self.document.len_chars());
        if extend_selection {
            if self.selection_anchor.is_none() {
                self.selection_anchor = Some(self.cursor);
            }
        } else {
            self.selection_anchor = None;
        }
        self.cursor = cursor;
    }

    /// Select the whole document.
    pub fn select_all(&mut self) {
        self.selection_anchor = Some(0);
        self.cursor = self.document.len_chars();
    }

    /// Insert text, replacing the selection. Returns the cursor after insertion.
    pub fn insert_text(&mut self, text: &str) -> Result<usize, EditError> {
        let (start, end) = self.selection_range().unwrap_or((self.cursor, self.cursor));
        let cursor = self.document.replace_range(start, end, text)?;
        self.cursor = cursor;
        self.selection_anchor = None;
        Ok(cursor)
    }

    /// Insert a newline with the current line's leading indentation.
    pub fn insert_newline_with_indent(&mut self) -> Result<usize, EditError> {
        let (line, _) = self.document.line_col(self.cursor);
        let text = self.document.line(line);
        let indent: String = text.chars().take_while(|ch| ch.is_whitespace()).collect();
        self.insert_text(&format!("\n{indent}"))
    }

    /// Backspace one grapheme or delete the selection.
    pub fn backspace(&mut self) -> Result<(), EditError> {
        if let Some((start, end)) = self.selection_range() {
            self.document.replace_range(start, end, "")?;
            self.cursor = start;
            self.selection_anchor = None;
            return Ok(());
        }
        if self.cursor == 0 {
            return Ok(());
        }
        let start = self.prev_grapheme(self.cursor);
        self.document.replace_range(start, self.cursor, "")?;
        self.cursor = start;
        Ok(())
    }

    /// Delete one grapheme forwards or delete the selection.
    pub fn delete_forward(&mut self) -> Result<(), EditError> {
        if let Some((start, end)) = self.selection_range() {
            self.document.replace_range(start, end, "")?;
            self.cursor = start;
            self.selection_anchor = None;
            return Ok(());
        }
        if self.cursor >= self.document.len_chars() {
            return Ok(());
        }
        let end = self.next_grapheme(self.cursor);
        self.document.replace_range(self.cursor, end, "")?;
        Ok(())
    }

    /// Undo one edit group.
    pub fn undo(&mut self) {
        if let Some(cursor) = self.document.undo() {
            self.cursor = cursor;
            self.selection_anchor = None;
        }
    }

    /// Redo one edit group.
    pub fn redo(&mut self) {
        if let Some(cursor) = self.document.redo() {
            self.cursor = cursor;
            self.selection_anchor = None;
        }
    }

    /// Move left by one grapheme.
    pub fn move_left(&mut self, extend: bool) {
        let next = self.prev_grapheme(self.cursor);
        self.set_cursor(next, extend);
    }

    /// Move right by one grapheme.
    pub fn move_right(&mut self, extend: bool) {
        let next = self.next_grapheme(self.cursor);
        self.set_cursor(next, extend);
    }

    /// Move vertically, preserving the character column where possible.
    pub fn move_vertical(&mut self, lines: isize, extend: bool) {
        let (line, column) = self.document.line_col(self.cursor);
        let last = self.document.len_lines().saturating_sub(1) as isize;
        let target = (line as isize + lines).clamp(0, last) as usize;
        let index = self.document.char_index(target, column);
        self.set_cursor(index, extend);
    }

    /// Move to the start or end of the current line.
    pub fn move_home_end(&mut self, end: bool, extend: bool) {
        let (line, _) = self.document.line_col(self.cursor);
        let column = if end {
            self.document.line_len_chars(line)
        } else {
            0
        };
        let index = self.document.char_index(line, column);
        self.set_cursor(index, extend);
    }

    /// Save the document with conflict protection.
    pub fn save(&mut self) -> Result<SaveOutcome, SaveError> {
        self.save_with_mode(SaveMode::IfUnchangedOnDisk)
    }

    /// Save the document with an explicit conflict policy.
    pub fn save_with_mode(&mut self, mode: SaveMode) -> Result<SaveOutcome, SaveError> {
        self.document.save(mode)
    }

    /// Reload from disk, discarding unsaved edits. The shell uses this only after an
    /// explicit user choice in the save-conflict bar.
    pub fn reload_discarding_changes(&mut self) -> Result<(), OpenError> {
        self.document.reload_discarding_changes()?;
        self.cursor = 0;
        self.selection_anchor = None;
        self.drag_anchor = None;
        self.x_scroll_chars = 0;
        Ok(())
    }

    /// Set the checkpoint text immediately before the latest agent turn.
    pub fn set_agent_base(&mut self, text: impl Into<String>) {
        self.agent_base = Some(text.into());
        self.gutter.bump_base();
    }

    /// Set the checkpoint text immediately after the latest agent turn. While the turn
    /// is running there is no result checkpoint; the current buffer is the in-progress result.
    pub fn set_agent_result_base(&mut self, text: impl Into<String>) {
        self.agent_result_base = Some(text.into());
        self.gutter.bump_base();
    }

    /// Clear the post-turn checkpoint without clearing the pre-turn base.
    pub fn clear_agent_result_base(&mut self) {
        self.agent_result_base = None;
        self.gutter.bump_base();
    }

    /// Clear both agent checkpoints.
    pub fn clear_agent_base(&mut self) {
        self.agent_base = None;
        self.agent_result_base = None;
        self.gutter.bump_base();
    }

    /// Set the uncommitted/HEAD base. Until git wiring lands this defaults to the
    /// text as opened, which makes local typing visible as user edits.
    pub fn set_uncommitted_base(&mut self, text: impl Into<String>) {
        self.user_base = Some(text.into());
        self.gutter.bump_base();
    }

    /// Clear the uncommitted/HEAD base and its gutter marks.
    pub fn clear_uncommitted_base(&mut self) {
        self.user_base = None;
        self.gutter.bump_base();
    }

    /// Latest asynchronous gutter marks.
    pub fn gutter_marks(&self) -> Option<&GutterMarks> {
        self.gutter.marks()
    }

    /// Latest asynchronous highlighted document.
    pub fn highlighted(&self) -> Option<&HighlightedCode> {
        self.highlight.highlighted()
    }

    /// Whether a highlight request is outside the UI thread or waiting to be applied.
    pub fn highlight_pending(&self) -> bool {
        self.highlight.pending()
    }

    /// Whether the gutter input changed recently enough that a later frame is needed
    /// to submit or apply its worker result.
    pub(crate) fn gutter_needs_wakeup(&self) -> bool {
        self.gutter.needs_wakeup()
    }

    /// Service both background jobs. Called once per frame by the view.
    pub fn sync_background(&mut self) {
        let version = self.document.revision();
        let len_bytes = self.document.len_bytes();
        let rope = self.document.rope();
        self.highlight.sync(version, len_bytes, &rope);
        self.gutter.sync(
            version,
            &self.agent_base,
            &self.agent_result_base,
            &self.user_base,
            &rope,
        );
        self.highlight.poll();
        self.gutter.poll();
    }

    /// Test hook for deterministic gutter assertions.
    pub fn set_gutter_marks_for_test(&mut self, marks: GutterMarks) {
        self.gutter.set_marks_for_test(marks);
    }

    fn next_grapheme(&self, position: usize) -> usize {
        if position >= self.document.len_chars() {
            return self.document.len_chars();
        }
        let end = (position + 64).min(self.document.len_chars());
        let text = self.document.slice_chars(position, end);
        if let Some(grapheme) = text.graphemes(true).next() {
            return (position + grapheme.chars().count()).min(self.document.len_chars());
        }
        end
    }

    fn prev_grapheme(&self, position: usize) -> usize {
        if position == 0 {
            return 0;
        }
        let start = position.saturating_sub(64);
        let text = self.document.slice_chars(start, position);
        let offset = position - start;
        let mut cursor = 0;
        let mut grapheme_start = 0;
        for grapheme in text.graphemes(true) {
            if cursor < offset {
                grapheme_start = cursor;
            }
            cursor += grapheme.chars().count();
        }
        start + grapheme_start
    }
}
