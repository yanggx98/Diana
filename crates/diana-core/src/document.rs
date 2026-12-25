//! A note being edited: text plus the file format facts needed to save it byte-faithfully.

use std::hash::{DefaultHasher, Hash, Hasher};
use std::ops::Range;
use std::time::Instant;

use thiserror::Error;
use unicode_segmentation::UnicodeSegmentation;

use crate::{Buffer, EditKind, History, Selection, motion};

const BOM: &[u8] = &[0xEF, 0xBB, 0xBF];

/// Line ending style of a file on disk. The buffer always holds `\n`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Eol {
    Lf,
    CrLf,
}

#[derive(Debug, Error, PartialEq, Eq)]
pub enum DocumentError {
    #[error("the file is not valid UTF-8")]
    InvalidUtf8,
}

/// Hash of file contents, to notice that a file changed on disk (stable within one run).
pub fn content_hash(bytes: &[u8]) -> u64 {
    let mut hasher = DefaultHasher::new();
    bytes.hash(&mut hasher);
    hasher.finish()
}

/// The note text, its selection and undo history, and what is needed to write it back.
#[derive(Debug)]
pub struct Document {
    pub(crate) buffer: Buffer,
    pub(crate) history: History,
    pub(crate) selection: Selection,
    bom: bool,
    eol: Eol,
    /// The text as last read from or written to disk.
    saved_text: String,
    /// The bytes as last read from or written to disk.
    original_bytes: Vec<u8>,
    disk_hash: u64,
}

impl Document {
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, DocumentError> {
        let bom = bytes.starts_with(BOM);
        let body = if bom { &bytes[BOM.len()..] } else { bytes };
        let raw = std::str::from_utf8(body).map_err(|_| DocumentError::InvalidUtf8)?;
        let crlf = raw.matches("\r\n").count();
        let lf = raw.matches('\n').count() - crlf;
        let eol = if crlf > 0 && crlf >= lf {
            Eol::CrLf
        } else {
            Eol::Lf
        };
        let text = raw.replace("\r\n", "\n");
        Ok(Self {
            buffer: Buffer::new(text.clone()),
            history: History::new(),
            selection: Selection::caret(0),
            bom,
            eol,
            saved_text: text,
            original_bytes: bytes.to_vec(),
            disk_hash: content_hash(bytes),
        })
    }

    pub fn new_empty() -> Self {
        Self::from_bytes(b"").expect("empty input is valid UTF-8")
    }

    pub fn text(&self) -> &str {
        self.buffer.as_str()
    }

    pub fn selection(&self) -> Selection {
        self.selection
    }

    pub fn eol(&self) -> Eol {
        self.eol
    }

    pub fn has_bom(&self) -> bool {
        self.bom
    }

    pub fn disk_hash(&self) -> u64 {
        self.disk_hash
    }

    /// Whether the text differs from what is on disk (compares text, so undoing back to the
    /// saved text is "not modified").
    pub fn is_modified(&self) -> bool {
        self.buffer.as_str() != self.saved_text
    }

    /// The bytes to write. An unmodified document returns the original bytes untouched.
    pub fn to_bytes(&self) -> Vec<u8> {
        if !self.is_modified() {
            return self.original_bytes.clone();
        }
        let mut out = Vec::with_capacity(self.buffer.len() + BOM.len());
        if self.bom {
            out.extend_from_slice(BOM);
        }
        match self.eol {
            Eol::Lf => out.extend_from_slice(self.buffer.as_str().as_bytes()),
            Eol::CrLf => {
                out.extend_from_slice(self.buffer.as_str().replace('\n', "\r\n").as_bytes())
            }
        }
        out
    }

    /// Call after `bytes_written` (made from `saved_text`) were written to disk and the file's
    /// hash became `new_hash`. The text is passed in because it may have been edited again
    /// while the write was in flight; such edits stay unsaved.
    pub fn mark_saved(&mut self, saved_text: String, bytes_written: &[u8], new_hash: u64) {
        self.saved_text = saved_text;
        self.original_bytes = bytes_written.to_vec();
        self.disk_hash = new_hash;
    }

    // ---- selection and motion -----------------------------------------------------------

    /// Sets the selection and ends the current undo group.
    pub fn set_selection(&mut self, selection: Selection) {
        let text = self.buffer.as_str();
        self.selection = Selection {
            anchor: text.floor_char_boundary(selection.anchor),
            head: text.floor_char_boundary(selection.head),
        };
        self.history.break_group();
    }

    pub fn select_all(&mut self) {
        self.set_selection(Selection {
            anchor: 0,
            head: self.buffer.len(),
        });
    }

    fn move_head(&mut self, target: usize, extend: bool) {
        let anchor = if extend {
            self.selection.anchor
        } else {
            target
        };
        self.set_selection(Selection {
            anchor,
            head: target,
        });
    }

    pub fn move_left(&mut self, extend: bool) {
        if !extend && !self.selection.is_empty() {
            let start = self.selection.range().start;
            return self.move_head(start, false);
        }
        let to = motion::prev_grapheme(self.text(), self.selection.head);
        self.move_head(to, extend);
    }

    pub fn move_right(&mut self, extend: bool) {
        if !extend && !self.selection.is_empty() {
            let end = self.selection.range().end;
            return self.move_head(end, false);
        }
        let to = motion::next_grapheme(self.text(), self.selection.head);
        self.move_head(to, extend);
    }

    pub fn move_word_left(&mut self, extend: bool) {
        let to = motion::prev_word(self.text(), self.selection.head);
        self.move_head(to, extend);
    }

    pub fn move_word_right(&mut self, extend: bool) {
        let to = motion::next_word(self.text(), self.selection.head);
        self.move_head(to, extend);
    }

    pub fn move_line_start(&mut self, extend: bool) {
        let to = motion::line_range(self.text(), self.selection.head).start;
        self.move_head(to, extend);
    }

    pub fn move_line_end(&mut self, extend: bool) {
        let to = motion::line_range(self.text(), self.selection.head).end;
        self.move_head(to, extend);
    }

    pub fn move_doc_start(&mut self, extend: bool) {
        self.move_head(0, extend);
    }

    pub fn move_doc_end(&mut self, extend: bool) {
        let end = self.buffer.len();
        self.move_head(end, extend);
    }

    // ---- editing ------------------------------------------------------------------------

    /// Replaces `range` with `text` (line endings normalized) and puts the caret after it.
    pub fn replace(&mut self, range: Range<usize>, text: &str, kind: EditKind, now: Instant) {
        let before = self.selection;
        let edit = self.buffer.replace(range.clone(), text);
        let after = Selection::caret(range.start + edit.new.len());
        self.history.record(edit, before, after, kind, now);
        self.selection = after;
    }

    /// Types or pastes `text` over the selection. One grapheme of typing coalesces with its
    /// neighbours in undo; a newline or a longer paste is its own step.
    pub fn insert(&mut self, text: &str, now: Instant) {
        let kind = if text.is_empty() {
            EditKind::Delete
        } else if !text.contains(['\n', '\r']) && text.graphemes(true).count() == 1 {
            EditKind::Insert
        } else {
            EditKind::Other
        };
        self.replace(self.selection.range(), text, kind, now);
    }

    fn delete_by(&mut self, now: Instant, step: fn(&str, usize) -> usize) {
        if !self.selection.is_empty() {
            return self.replace(self.selection.range(), "", EditKind::Delete, now);
        }
        let at = self.selection.head;
        let other = step(self.text(), at);
        if other != at {
            self.replace(other.min(at)..other.max(at), "", EditKind::Delete, now);
        }
    }

    pub fn backspace(&mut self, now: Instant) {
        self.delete_by(now, motion::prev_grapheme);
    }

    pub fn delete_forward(&mut self, now: Instant) {
        self.delete_by(now, motion::next_grapheme);
    }

    pub fn delete_word_backward(&mut self, now: Instant) {
        self.delete_by(now, motion::prev_word);
    }

    pub fn delete_word_forward(&mut self, now: Instant) {
        self.delete_by(now, motion::next_word);
    }

    /// Input-method composition: the first call opens one undo step, later ones extend it.
    pub fn replace_marked(&mut self, range: Range<usize>, text: &str, now: Instant, first: bool) {
        if first {
            return self.replace(range, text, EditKind::Other, now);
        }
        let edit = self.buffer.replace(range.clone(), text);
        let after = Selection::caret(range.start + edit.new.len());
        self.history.extend_last(edit, after);
        self.selection = after;
    }

    /// Enter: continues a list or quote, otherwise inserts a newline (one undo step).
    pub fn enter(&mut self, now: Instant) {
        self.enter_with_spacing(now, false);
    }

    /// Format only the text left on the completed line, together with the newline in one edit.
    pub fn enter_with_spacing(&mut self, now: Instant, auto_space: bool) {
        let text = self.text();
        let spans = crate::markdown::parse(text);
        let range = self.selection.range();
        let mut edit = crate::list_edit::enter_edit_with_spans(text, self.selection, &spans)
            .unwrap_or_else(|| crate::FormatEdit {
                selection: Selection::caret(range.start + 1),
                range,
                replacement: "\n".into(),
            });
        let end = edit.range.start;
        let start = motion::line_range(text, end).start;
        // Empty selections mean "whole note" to format_spacing. Exiting an empty list
        // or quote can also consume Enter without creating a new line.
        if auto_space
            && start < end
            && edit.replacement.starts_with('\n')
            && let Some(spaced) = crate::spacing::format_spacing(
                text,
                &spans,
                Selection {
                    anchor: start,
                    head: end,
                },
            )
        {
            edit.range.start = start;
            edit.replacement.insert_str(0, &spaced.edit.replacement);
            edit.selection = Selection::caret(start + edit.replacement.len());
        }
        self.apply_edit(edit, now);
    }

    /// Tab or Shift+Tab (`outdent`) on list lines. Returns whether anything changed; when it
    /// did not (the lines are not all list items, or are already at the left edge) the caller
    /// decides what the key does instead.
    pub fn indent(&mut self, outdent: bool, now: Instant) -> bool {
        let Some(edit) = crate::list_edit::indent_edit(self.text(), self.selection, outdent) else {
            return false;
        };
        self.replace(edit.range, &edit.replacement, EditKind::Other, now);
        self.selection = edit.selection;
        true
    }

    /// Indents or outdents every line touched by the selection (for Source-mode Tab / Shift+Tab).
    pub fn indent_lines(&mut self, outdent: bool, now: Instant) -> bool {
        let Some(edit) = crate::list_edit::indent_lines_edit(self.text(), self.selection, outdent)
        else {
            return false;
        };
        self.replace(edit.range, &edit.replacement, EditKind::Other, now);
        self.selection = edit.selection;
        true
    }

    /// Applies a toolbar format to the selection as one undo step.
    pub fn apply_format(&mut self, format: crate::Format, now: Instant) {
        let edit = crate::apply_format(self.text(), self.selection, format);
        self.replace(edit.range, &edit.replacement, EditKind::Other, now);
        self.selection = edit.selection;
    }

    /// Applies a ready-made edit (a slash command, say) as one undo step and selects what it
    /// says.
    pub fn apply_edit(&mut self, edit: crate::FormatEdit, now: Instant) {
        self.replace(edit.range, &edit.replacement, EditKind::Other, now);
        self.selection = edit.selection;
    }

    pub fn undo(&mut self) -> bool {
        self.undo_range().is_some()
    }

    /// Undoes the last entry and returns the affected byte range in the resulting text.
    pub fn undo_range(&mut self) -> Option<Range<usize>> {
        let (selection, range) = self.history.undo_with_range(&mut self.buffer)?;
        self.selection = selection;
        Some(range)
    }

    pub fn redo(&mut self) -> bool {
        self.redo_range().is_some()
    }

    /// Redoes the last undone entry and returns the affected byte range in the resulting text.
    pub fn redo_range(&mut self) -> Option<Range<usize>> {
        let (selection, range) = self.history.redo_with_range(&mut self.buffer)?;
        self.selection = selection;
        Some(range)
    }

    #[cfg(test)]
    fn set_text_for_test(&mut self, text: &str) {
        let len = self.buffer.len();
        self.buffer.replace(0..len, text);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_lf_file() {
        let d = Document::from_bytes(b"a\nb\n").unwrap();
        assert_eq!(d.text(), "a\nb\n");
        assert_eq!(d.eol(), Eol::Lf);
        assert!(!d.has_bom());
        assert_eq!(d.to_bytes(), b"a\nb\n");
        assert!(!d.is_modified());
    }

    #[test]
    fn bom_and_crlf_are_stripped_and_restored() {
        let mut bytes = vec![0xEF, 0xBB, 0xBF];
        bytes.extend_from_slice(b"a\r\nb");
        let mut d = Document::from_bytes(&bytes).unwrap();
        assert_eq!(d.text(), "a\nb");
        assert!(d.has_bom());
        assert_eq!(d.eol(), Eol::CrLf);
        d.set_text_for_test("aX\nb");
        let mut expected = vec![0xEF, 0xBB, 0xBF];
        expected.extend_from_slice(b"aX\r\nb");
        assert_eq!(d.to_bytes(), expected);
    }

    #[test]
    fn unmodified_mixed_endings_round_trip() {
        let d = Document::from_bytes(b"a\r\nb\nc").unwrap();
        assert_eq!(d.to_bytes(), b"a\r\nb\nc");
    }

    #[test]
    fn invalid_utf8_is_an_error() {
        assert_eq!(
            Document::from_bytes(&[0xFF, 0xFE, 0x41]).err(),
            Some(DocumentError::InvalidUtf8)
        );
    }

    #[test]
    fn empty_file() {
        let d = Document::from_bytes(b"").unwrap();
        assert_eq!(d.text(), "");
        assert_eq!(d.to_bytes(), b"");
        assert_eq!(d.disk_hash(), content_hash(b""));
    }

    #[test]
    fn no_trailing_newline_is_preserved() {
        let mut d = Document::from_bytes(b"abc").unwrap();
        d.set_text_for_test("abcd");
        assert_eq!(d.to_bytes(), b"abcd");
    }

    #[test]
    fn mark_saved_updates_state() {
        let mut d = Document::from_bytes(b"a").unwrap();
        d.set_text_for_test("ab");
        assert!(d.is_modified());
        let written = d.to_bytes();
        let hash = content_hash(&written);
        d.mark_saved(d.text().to_owned(), &written, hash);
        assert_eq!(d.disk_hash(), hash);
        assert!(!d.is_modified());
        assert_eq!(d.to_bytes(), b"ab");
    }
}

#[cfg(test)]
mod editing_tests {
    use super::*;
    use std::time::Instant;

    fn doc(text: &str) -> Document {
        Document::from_bytes(text.as_bytes()).unwrap()
    }

    fn caret(d: &mut Document, at: usize) {
        d.set_selection(Selection::caret(at));
    }

    #[test]
    fn typing_and_backspace() {
        let mut d = doc("");
        let now = Instant::now();
        d.insert("a", now);
        d.insert("b", now);
        assert_eq!(d.text(), "ab");
        assert_eq!(d.selection(), Selection::caret(2));
        d.backspace(now);
        assert_eq!(d.text(), "a");
    }

    #[test]
    fn backspace_removes_whole_grapheme() {
        let now = Instant::now();
        let mut d = doc("a👍🏽");
        caret(&mut d, 9);
        d.backspace(now);
        assert_eq!(d.text(), "a");
        let mut d = doc("e\u{301}");
        caret(&mut d, 3);
        d.backspace(now);
        assert_eq!(d.text(), "");
    }

    #[test]
    fn delete_forward_at_end_is_noop() {
        let mut d = doc("ab");
        caret(&mut d, 2);
        d.delete_forward(Instant::now());
        assert_eq!(d.text(), "ab");
        assert!(!d.is_modified());
    }

    #[test]
    fn backspace_with_selection_deletes_selection() {
        let mut d = doc("hello");
        d.set_selection(Selection { anchor: 1, head: 4 });
        d.backspace(Instant::now());
        assert_eq!(d.text(), "ho");
        assert_eq!(d.selection(), Selection::caret(1));
    }

    #[test]
    fn word_delete_and_move() {
        let now = Instant::now();
        let mut d = doc("hello world");
        caret(&mut d, 11);
        d.delete_word_backward(now);
        assert_eq!(d.text(), "hello ");
        caret(&mut d, 0);
        d.move_word_right(false);
        assert_eq!(d.selection(), Selection::caret(5));
        d.move_word_left(false);
        assert_eq!(d.selection(), Selection::caret(0));
        d.delete_word_forward(now);
        assert_eq!(d.text(), " ");
    }

    #[test]
    fn left_right_collapse_selection() {
        let mut d = doc("abcd");
        d.set_selection(Selection { anchor: 1, head: 3 });
        d.move_left(false);
        assert_eq!(d.selection(), Selection::caret(1));
        d.set_selection(Selection { anchor: 1, head: 3 });
        d.move_right(false);
        assert_eq!(d.selection(), Selection::caret(3));
    }

    #[test]
    fn extend_keeps_anchor() {
        let mut d = doc("abcd");
        caret(&mut d, 1);
        d.move_right(true);
        d.move_right(true);
        assert_eq!(d.selection(), Selection { anchor: 1, head: 3 });
        d.move_left(true);
        assert_eq!(d.selection(), Selection { anchor: 1, head: 2 });
    }

    #[test]
    fn line_and_doc_moves_use_hard_lines() {
        let mut d = doc("ab\ncd\nef");
        caret(&mut d, 4);
        d.move_line_start(false);
        assert_eq!(d.selection(), Selection::caret(3));
        d.move_line_end(false);
        assert_eq!(d.selection(), Selection::caret(5));
        d.move_doc_end(false);
        assert_eq!(d.selection(), Selection::caret(8));
        d.move_doc_start(true);
        assert_eq!(d.selection(), Selection { anchor: 8, head: 0 });
    }

    #[test]
    fn paste_with_crlf_is_normalized() {
        let mut d = doc("x\r\ny\r\n");
        caret(&mut d, 1);
        d.insert("a\r\nb", Instant::now());
        assert_eq!(d.text(), "xa\nb\ny\n");
        assert_eq!(d.to_bytes(), b"xa\r\nb\r\ny\r\n");
    }

    #[test]
    fn modified_tracks_text_not_history() {
        let now = Instant::now();
        let mut d = doc("");
        d.insert("a", now);
        assert!(d.is_modified());
        let bytes = d.to_bytes();
        d.mark_saved(d.text().to_owned(), &bytes, content_hash(&bytes));
        assert!(!d.is_modified());
        d.insert("\n", now);
        assert!(d.is_modified());
        assert!(d.undo());
        assert!(!d.is_modified(), "undo back to the saved text is saved");
        assert!(d.undo());
        assert!(d.is_modified(), "undo past the saved point is unsaved");
    }

    #[test]
    fn edits_made_during_a_save_stay_unsaved() {
        let now = Instant::now();
        let mut d = doc("");
        d.insert("a", now);
        let (snapshot, bytes) = (d.text().to_owned(), d.to_bytes());
        d.insert(
            "
", now,
        ); // typed while the write was in flight
        d.mark_saved(snapshot, &bytes, content_hash(&bytes));
        assert!(d.is_modified());
        assert_eq!(d.disk_hash(), content_hash(b"a"));
    }

    #[test]
    fn undo_redo_restore_selection() {
        let mut d = doc("hello");
        d.set_selection(Selection { anchor: 1, head: 3 });
        d.insert("X", Instant::now());
        assert_eq!(d.text(), "hXlo");
        assert!(d.undo());
        assert_eq!(d.text(), "hello");
        assert_eq!(d.selection(), Selection { anchor: 1, head: 3 });
        assert!(d.redo());
        assert_eq!(d.text(), "hXlo");
        assert_eq!(d.selection(), Selection::caret(2));
    }

    #[test]
    fn ime_composition_is_one_undo_step() {
        let now = Instant::now();
        let mut d = doc("");
        d.replace_marked(0..0, "n", now, true);
        d.replace_marked(0..1, "ni", now, false);
        d.replace_marked(0..2, "你", now, false);
        assert_eq!(d.text(), "你");
        assert!(d.undo());
        assert_eq!(d.text(), "");
    }
}
