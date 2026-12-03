//! Document storage, encoding detection, undo history and conflict-safe saving.

use std::collections::hash_map::DefaultHasher;
use std::fs::{self, File, OpenOptions};
use std::hash::Hasher;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

use ropey::Rope;
use thiserror::Error;

const MAX_FILE_BYTES: u64 = 64 * 1024 * 1024;
const UNDO_COALESCE: Duration = Duration::from_millis(500);

/// Dominant line ending of the file on disk. Text inside the rope is always LF.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LineEnding {
    /// Unix line endings.
    Lf,
    /// Windows line endings.
    CrLf,
}

impl LineEnding {
    fn as_str(self) -> &'static str {
        match self {
            Self::Lf => "\n",
            Self::CrLf => "\r\n",
        }
    }
}

/// Why a document cannot be edited or saved.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReadOnlyReason {
    /// The bytes were not valid UTF-8. They are shown lossily and never written back.
    NotUtf8,
    /// LF and CRLF are both present. The file is shown read-only so saving cannot
    /// silently rewrite unrelated lines to one ending.
    MixedLineEndings,
}

/// Document state as the shell presents it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DocState {
    /// Buffer and disk stamp agree.
    Clean,
    /// Buffer has unsaved edits.
    Dirty,
    /// The file changed on disk after it was loaded.
    ConflictOnDisk,
    /// The file no longer exists on disk.
    DeletedOnDisk,
    /// The file can be viewed but not edited.
    ReadOnly(ReadOnlyReason),
}

/// File identity at load or save time. Only content participates in conflict
/// detection; metadata-only touches are not edits.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Stamp {
    hash: u64,
}

impl Stamp {
    fn for_bytes(bytes: &[u8]) -> Self {
        Self {
            hash: hash_disk_bytes(bytes),
        }
    }

    fn read(path: &Path) -> Result<Option<Self>, std::io::Error> {
        match fs::read(path) {
            Ok(bytes) => Ok(Some(Self::for_bytes(&bytes))),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(err) => Err(err),
        }
    }
}

pub(crate) fn hash_disk_bytes(bytes: &[u8]) -> u64 {
    let mut hasher = DefaultHasher::new();
    hasher.write(bytes);
    hasher.finish()
}

/// Errors opening a document.
#[derive(Debug, Error)]
pub enum OpenError {
    /// The file could not be read.
    #[error("read {}: {source}", path.display())]
    Io {
        /// File path.
        path: PathBuf,
        /// OS error.
        source: std::io::Error,
    },
    /// Binary files are refused rather than displayed as editable text.
    #[error("{} is a binary file", path.display())]
    Binary {
        /// File path.
        path: PathBuf,
    },
    /// Files above the editor budget are refused.
    #[error("{} is too large to open ({len} bytes)", path.display())]
    TooLarge {
        /// File path.
        path: PathBuf,
        /// Size in bytes.
        len: u64,
    },
}

/// Errors editing a document.
#[derive(Debug, Error, PartialEq, Eq)]
pub enum EditError {
    /// The document is read-only.
    #[error("document is read-only")]
    ReadOnly,
    /// A char range was outside the rope or inverted.
    #[error("invalid edit range")]
    InvalidRange,
}

/// Save mode for [`Document::save`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SaveMode {
    /// Refuse to overwrite a file whose disk stamp changed since load or the last save.
    IfUnchangedOnDisk,
    /// Overwrite even when the disk stamp changed. The shell asks before using this.
    Overwrite,
}

/// Result of a save call.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SaveOutcome {
    /// Bytes were written and the document is clean.
    Saved,
    /// There were no unsaved edits.
    Unchanged,
    /// The disk file changed after our stamp. Nothing was overwritten.
    Conflict,
    /// The document is read-only. Nothing was written.
    ReadOnly,
}

/// Errors writing a document.
#[derive(Debug, Error)]
pub enum SaveError {
    /// The file or its temporary sibling could not be written.
    #[error("save {}: {source}", path.display())]
    Io {
        /// Target path.
        path: PathBuf,
        /// OS error.
        source: std::io::Error,
    },
    /// The target's permissions reject writes. This is detected before a temporary
    /// file is written so the failure is cheap and explicit.
    #[error("save {}: target is read-only", path.display())]
    ReadOnly {
        /// Target path.
        path: PathBuf,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum EditKind {
    Insert,
    Delete,
    Replace,
}

struct EditRecord {
    before: Rope,
    after: Rope,
    before_revision: u64,
    after_revision: u64,
    cursor_before: usize,
    cursor_after: usize,
    kind: EditKind,
    end_char: usize,
    at: Instant,
}

/// One text document. Positions in the public API are rope char indices.
pub struct Document {
    path: PathBuf,
    rope: Rope,
    line_ending: LineEnding,
    bom: bool,
    read_only: Option<ReadOnlyReason>,
    stamp: Option<Stamp>,
    revision: u64,
    change_revision: u64,
    saved_revision: u64,
    undo: Vec<EditRecord>,
    redo: Vec<EditRecord>,
}

impl Document {
    /// Open a UTF-8 text file. Invalid UTF-8 becomes a read-only lossy view; binary
    /// content is refused. CRLF is normalized inside the rope and restored on save.
    pub fn open(path: impl AsRef<Path>) -> Result<Self, OpenError> {
        let path = path.as_ref().to_path_buf();
        let len = fs::metadata(&path)
            .map(|m| m.len())
            .map_err(|source| OpenError::Io {
                path: path.clone(),
                source,
            })?;
        if len > MAX_FILE_BYTES {
            return Err(OpenError::TooLarge { path, len });
        }
        let bytes = fs::read(&path).map_err(|source| OpenError::Io {
            path: path.clone(),
            source,
        })?;
        if is_binary(&bytes) {
            return Err(OpenError::Binary { path });
        }
        let stamp = Some(Stamp::for_bytes(&bytes));
        let (bom, bytes) = match bytes.strip_prefix(b"\xef\xbb\xbf") {
            Some(rest) => (true, rest.to_vec()),
            None => (false, bytes),
        };
        let (decoded, read_only) = match String::from_utf8(bytes) {
            Ok(text) => (text, None),
            Err(err) => (
                String::from_utf8_lossy(err.as_bytes()).into_owned(),
                Some(ReadOnlyReason::NotUtf8),
            ),
        };
        let read_only = read_only
            .or(has_mixed_line_endings(&decoded).then_some(ReadOnlyReason::MixedLineEndings));
        let line_ending = detect_line_ending(&decoded);
        let normalized = normalize_newlines(&decoded);
        Ok(Self::parts(
            path,
            normalized,
            line_ending,
            bom,
            read_only,
            stamp,
        ))
    }

    /// Make an in-memory document, used by tests and by a later new-file command.
    pub fn from_text(path: impl AsRef<Path>, text: &str) -> Self {
        let read_only = has_mixed_line_endings(text).then_some(ReadOnlyReason::MixedLineEndings);
        Self::parts(
            path.as_ref().to_path_buf(),
            normalize_newlines(text),
            detect_line_ending(text),
            text.starts_with('\u{feff}'),
            read_only,
            None,
        )
    }

    fn parts(
        path: PathBuf,
        text: String,
        line_ending: LineEnding,
        bom: bool,
        read_only: Option<ReadOnlyReason>,
        stamp: Option<Stamp>,
    ) -> Self {
        Self {
            path,
            rope: Rope::from_str(&text),
            line_ending,
            bom,
            read_only,
            stamp,
            revision: 0,
            change_revision: 0,
            saved_revision: 0,
            undo: Vec::new(),
            redo: Vec::new(),
        }
    }

    /// Path on disk.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Clone of the rope. Rope clones share structure, so workers can hold this cheaply.
    pub fn rope(&self) -> Rope {
        self.rope.clone()
    }

    /// Whole normalized text. This copies and is intended for find/save/worker input,
    /// not per-frame painting.
    pub fn text(&self) -> String {
        self.rope.to_string()
    }

    /// Number of rope lines.
    pub fn len_lines(&self) -> usize {
        self.rope.len_lines()
    }

    /// Number of rope chars.
    pub fn len_chars(&self) -> usize {
        self.rope.len_chars()
    }

    /// Number of bytes in the normalized text.
    pub fn len_bytes(&self) -> usize {
        self.rope.len_bytes()
    }

    /// A line without its LF line terminator. Lone carriage returns are content,
    /// not terminators, and are preserved in the rope.
    pub fn line(&self, line: usize) -> String {
        if line >= self.rope.len_lines() {
            return String::new();
        }
        let mut text = self.rope.line(line).to_string();
        if text.ends_with('\n') {
            text.pop();
        }
        text
    }

    /// Line length in chars, excluding the line terminator.
    pub fn line_len_chars(&self, line: usize) -> usize {
        self.line(line).chars().count()
    }

    /// Convert a line and char column to a rope char index.
    pub fn char_index(&self, line: usize, column: usize) -> usize {
        let line = line.min(self.rope.len_lines().saturating_sub(1));
        self.rope.line_to_char(line) + column.min(self.line_len_chars(line))
    }

    /// Convert a rope char index to a line and char column.
    pub fn line_col(&self, char_index: usize) -> (usize, usize) {
        let char_index = char_index.min(self.rope.len_chars());
        let line = self.rope.char_to_line(char_index);
        (line, char_index - self.rope.line_to_char(line))
    }

    /// Text slice as a string.
    pub fn slice_chars(&self, start: usize, end: usize) -> String {
        let end = end.min(self.rope.len_chars());
        let start = start.min(end);
        self.rope.slice(start..end).to_string()
    }

    /// Current document revision. Every edit, undo and redo changes it.
    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// Monotonic mutation revision used by caches. Unlike the undo revision, this
    /// never returns to an earlier value when undo/redo moves through history.
    pub(crate) fn change_revision(&self) -> u64 {
        self.change_revision
    }

    /// Whether the buffer differs from the saved or loaded revision.
    pub fn is_dirty(&self) -> bool {
        self.revision != self.saved_revision
    }

    /// Line ending restored when saving.
    pub fn line_ending(&self) -> LineEnding {
        self.line_ending
    }

    /// Whether the file had a UTF-8 BOM.
    pub fn has_bom(&self) -> bool {
        self.bom
    }

    /// Read-only reason, if any.
    pub fn read_only(&self) -> Option<ReadOnlyReason> {
        self.read_only
    }

    /// Content fingerprint this buffer was loaded or last saved with.
    pub(crate) fn disk_fingerprint(&self) -> Option<u64> {
        self.stamp.map(|stamp| stamp.hash)
    }

    /// Presentation state for banners and status text.
    pub fn state(&self) -> Result<DocState, std::io::Error> {
        if let Some(reason) = self.read_only {
            return Ok(DocState::ReadOnly(reason));
        }
        match Stamp::read(&self.path)? {
            None if self.stamp.is_some() => Ok(DocState::DeletedOnDisk),
            Some(disk) if Some(disk) != self.stamp => Ok(DocState::ConflictOnDisk),
            _ if self.is_dirty() => Ok(DocState::Dirty),
            _ => Ok(DocState::Clean),
        }
    }

    /// Replace a char range. The edit is one undo entry; adjacent typing coalesces
    /// for 500 ms.
    pub fn replace_range(
        &mut self,
        start: usize,
        end: usize,
        text: &str,
    ) -> Result<usize, EditError> {
        if self.read_only.is_some() {
            return Err(EditError::ReadOnly);
        }
        if start > end || end > self.rope.len_chars() {
            return Err(EditError::InvalidRange);
        }
        let before = self.rope.clone();
        let before_revision = self.revision;
        self.rope.remove(start..end);
        self.rope.insert(start, text);
        let cursor_after = start + text.chars().count();
        let kind = if start == end {
            EditKind::Insert
        } else if text.is_empty() {
            EditKind::Delete
        } else {
            EditKind::Replace
        };
        self.revision += 1;
        self.change_revision += 1;
        self.redo.clear();
        let now = Instant::now();
        if kind == EditKind::Insert
            && let Some(last) = self.undo.last_mut()
            && last.kind == EditKind::Insert
            && last.end_char == start
            && now.duration_since(last.at) <= UNDO_COALESCE
        {
            last.after = self.rope.clone();
            last.after_revision = self.revision;
            last.cursor_after = cursor_after;
            last.end_char = cursor_after;
            last.at = now;
            return Ok(cursor_after);
        }
        self.undo.push(EditRecord {
            before,
            after: self.rope.clone(),
            before_revision,
            after_revision: self.revision,
            cursor_before: start,
            cursor_after,
            kind,
            end_char: cursor_after,
            at: now,
        });
        Ok(cursor_after)
    }

    /// Replace the whole text as one undoable edit.
    pub fn replace_all(&mut self, text: &str) -> Result<(), EditError> {
        self.replace_range(0, self.rope.len_chars(), text)
            .map(|_| ())
    }

    /// Undo one edit group. Returns the cursor position after the undo.
    pub fn undo(&mut self) -> Option<usize> {
        let record = self.undo.pop()?;
        self.rope = record.before.clone();
        self.revision = record.before_revision;
        self.change_revision += 1;
        let cursor = record.cursor_before;
        self.redo.push(record);
        Some(cursor)
    }

    /// Redo one edit group. Returns the cursor position after the redo.
    pub fn redo(&mut self) -> Option<usize> {
        let record = self.redo.pop()?;
        self.rope = record.after.clone();
        self.revision = record.after_revision;
        self.change_revision += 1;
        let cursor = record.cursor_after;
        self.undo.push(record);
        Some(cursor)
    }

    /// Save with conflict protection. Writes are staged beside the real symlink
    /// target, preserve permissions, and use an in-place write only when replacing
    /// the directory entry would break hard links.
    pub fn save(&mut self, mode: SaveMode) -> Result<SaveOutcome, SaveError> {
        if self.read_only.is_some() {
            return Ok(SaveOutcome::ReadOnly);
        }
        if !self.is_dirty() {
            return Ok(SaveOutcome::Unchanged);
        }
        let disk = Stamp::read(&self.path).map_err(|source| SaveError::Io {
            path: self.path.clone(),
            source,
        })?;
        if mode == SaveMode::IfUnchangedOnDisk && disk != self.stamp {
            return Ok(SaveOutcome::Conflict);
        }
        let target = real_save_target(&self.path);
        let metadata = match fs::metadata(&target) {
            Ok(metadata) => Some(metadata),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => None,
            Err(source) => {
                return Err(SaveError::Io {
                    path: self.path.clone(),
                    source,
                });
            }
        };
        if metadata
            .as_ref()
            .is_some_and(|metadata| metadata.permissions().readonly())
        {
            return Err(SaveError::ReadOnly {
                path: self.path.clone(),
            });
        }
        let bytes = self.serialize();
        let permissions = metadata.as_ref().map(fs::Metadata::permissions);
        let hard_linked = metadata
            .as_ref()
            .is_some_and(|metadata| hard_link_count(&target, metadata) > 1);
        if let Err(source) = write_preserving_links(&target, &bytes, permissions, hard_linked) {
            return Err(SaveError::Io {
                path: self.path.clone(),
                source,
            });
        }
        self.stamp = Some(Stamp::for_bytes(&bytes));
        self.saved_revision = self.revision;
        Ok(SaveOutcome::Saved)
    }

    /// Reload a clean buffer from disk. Dirty buffers are not overwritten.
    pub fn reload_clean(&mut self) -> Result<bool, OpenError> {
        if self.is_dirty() {
            return Ok(false);
        }
        self.reload_discarding_changes()?;
        Ok(true)
    }

    /// Reload from disk even when local edits are dirty. Call this only after the user
    /// explicitly chooses to discard those edits.
    pub fn reload_discarding_changes(&mut self) -> Result<(), OpenError> {
        let fresh = Self::open(&self.path)?;
        self.rope = fresh.rope;
        self.line_ending = fresh.line_ending;
        self.bom = fresh.bom;
        self.read_only = fresh.read_only;
        self.stamp = fresh.stamp;
        self.revision += 1;
        self.change_revision += 1;
        self.saved_revision = self.revision;
        self.undo.clear();
        self.redo.clear();
        Ok(())
    }

    fn serialize(&self) -> Vec<u8> {
        let mut text = self.rope.to_string();
        if self.line_ending == LineEnding::CrLf {
            text = text.replace('\n', self.line_ending.as_str());
        }
        let mut bytes = Vec::with_capacity(text.len() + 3);
        if self.bom {
            bytes.extend_from_slice(b"\xef\xbb\xbf");
        }
        bytes.extend_from_slice(text.as_bytes());
        bytes
    }
}

fn is_binary(bytes: &[u8]) -> bool {
    bytes.iter().take(8192).any(|byte| *byte == 0)
}

fn detect_line_ending(text: &str) -> LineEnding {
    let crlf = text.as_bytes().windows(2).filter(|w| w == b"\r\n").count();
    let lf = text.bytes().filter(|byte| *byte == b'\n').count();
    if crlf > 0 && crlf * 2 >= lf {
        LineEnding::CrLf
    } else {
        LineEnding::Lf
    }
}

fn normalize_newlines(text: &str) -> String {
    // CRLF is normalized because it is unambiguously a line terminator. A lone CR
    // may be meaningful content (for example inside a string literal), so it is
    // preserved byte-for-byte in the rope and on save.
    text.replace("\r\n", "\n")
}

fn has_mixed_line_endings(text: &str) -> bool {
    let bytes = text.as_bytes();
    let mut crlf = 0usize;
    let mut lf = 0usize;
    for (index, byte) in bytes.iter().enumerate() {
        if *byte == b'\n' {
            if index > 0 && bytes[index - 1] == b'\r' {
                crlf += 1;
            } else {
                lf += 1;
            }
        }
    }
    crlf > 0 && lf > 0
}

fn real_save_target(path: &Path) -> PathBuf {
    fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

fn write_preserving_links(
    target: &Path,
    bytes: &[u8],
    permissions: Option<fs::Permissions>,
    hard_linked: bool,
) -> std::io::Result<()> {
    let tmp = temp_save_path(target);
    let result = (|| -> std::io::Result<()> {
        {
            let mut file = File::create(&tmp)?;
            file.write_all(bytes)?;
            file.sync_all()?;
        }
        if let Some(permissions) = permissions {
            fs::set_permissions(&tmp, permissions)?;
        }
        if hard_linked {
            // Atomic replacement fundamentally cannot preserve hard links: every
            // directory entry must keep the same inode. For that uncommon case,
            // stage the bytes first and then rewrite the existing file in place.
            let mut file = OpenOptions::new().write(true).truncate(true).open(target)?;
            file.write_all(bytes)?;
            file.sync_all()?;
            drop(file);
            fs::remove_file(&tmp)?;
        } else {
            fs::rename(&tmp, target)?;
        }
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result
}

#[cfg(unix)]
fn hard_link_count(_path: &Path, metadata: &fs::Metadata) -> u64 {
    use std::os::unix::fs::MetadataExt;

    metadata.nlink()
}

#[cfg(windows)]
fn hard_link_count(path: &Path, _metadata: &fs::Metadata) -> u64 {
    let Ok(file) = File::open(path) else {
        return 1;
    };
    winapi_util::file::information(&file)
        .map(|info| info.number_of_links())
        .unwrap_or(1)
}

#[cfg(not(any(unix, windows)))]
fn hard_link_count(_path: &Path, _metadata: &fs::Metadata) -> u64 {
    // Stable std does not expose a link count on this platform. Keeping the atomic
    // rename is the safer default where hard-link detection is unavailable.
    1
}

fn temp_save_path(path: &Path) -> PathBuf {
    let mut name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "forge-save".to_owned());
    name.push_str(&format!(
        ".forge-save-{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or_default()
    ));
    path.with_file_name(name)
}
