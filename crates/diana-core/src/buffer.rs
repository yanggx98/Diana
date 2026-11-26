//! Text buffer, edits and selection. Offsets are byte offsets on char boundaries.

use std::ops::Range;

/// A selection: `anchor` stays put, `head` is the caret that moves.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Selection {
    pub anchor: usize,
    pub head: usize,
}

impl Selection {
    pub fn caret(at: usize) -> Self {
        Self {
            anchor: at,
            head: at,
        }
    }

    pub fn range(&self) -> Range<usize> {
        self.anchor.min(self.head)..self.anchor.max(self.head)
    }

    pub fn is_empty(&self) -> bool {
        self.anchor == self.head
    }

    pub fn reversed(&self) -> bool {
        self.head < self.anchor
    }
}

/// One replacement. `range` is in the coordinates from before the edit.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Edit {
    pub range: Range<usize>,
    pub old: String,
    pub new: String,
}

impl Edit {
    /// The edit that undoes this one.
    pub fn inverse(&self) -> Edit {
        Edit {
            range: self.range.start..self.range.start + self.new.len(),
            old: self.new.clone(),
            new: self.old.clone(),
        }
    }
}

/// The text being edited.
#[derive(Clone, Debug, Default)]
pub struct Buffer {
    text: String,
}

impl Buffer {
    /// Stores `text` as given (the caller normalizes line endings).
    pub fn new(text: impl Into<String>) -> Self {
        Self { text: text.into() }
    }

    pub fn as_str(&self) -> &str {
        &self.text
    }

    pub fn len(&self) -> usize {
        self.text.len()
    }

    pub fn is_empty(&self) -> bool {
        self.text.is_empty()
    }

    /// Replaces `range` with `new`; CRLF and lone CR in `new` become LF.
    pub fn replace(&mut self, range: Range<usize>, new: &str) -> Edit {
        let new = new.replace("\r\n", "\n").replace('\r', "\n");
        let edit = Edit {
            old: self.text[range.clone()].to_owned(),
            range,
            new,
        };
        self.apply(&edit);
        edit
    }

    /// Applies an edit exactly as recorded (no normalization).
    pub fn apply(&mut self, edit: &Edit) {
        debug_assert!(self.text.is_char_boundary(edit.range.start));
        debug_assert!(self.text.is_char_boundary(edit.range.end));
        self.text.replace_range(edit.range.clone(), &edit.new);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn replace_inserts_and_returns_edit() {
        let mut b = Buffer::new("abc");
        let e = b.replace(1..1, "X");
        assert_eq!(b.as_str(), "aXbc");
        assert_eq!(
            e,
            Edit {
                range: 1..1,
                old: String::new(),
                new: "X".into()
            }
        );
    }

    #[test]
    fn replace_deletes_range() {
        let mut b = Buffer::new("abc");
        let e = b.replace(0..2, "");
        assert_eq!(b.as_str(), "c");
        assert_eq!(e.old, "ab");
    }

    #[test]
    fn replace_normalizes_newlines_in_new_text() {
        let mut b = Buffer::new("");
        let e = b.replace(0..0, "a\r\nb\rc");
        assert_eq!(b.as_str(), "a\nb\nc");
        assert_eq!(e.new, "a\nb\nc");
    }

    #[test]
    fn inverse_restores_text() {
        let mut b = Buffer::new("hello world");
        let e = b.replace(0..5, "bye");
        b.apply(&e.inverse());
        assert_eq!(b.as_str(), "hello world");
    }

    #[test]
    fn selection_helpers() {
        let s = Selection { anchor: 5, head: 2 };
        assert_eq!(s.range(), 2..5);
        assert!(s.reversed());
        assert!(!s.is_empty());
        assert!(Selection::caret(3).is_empty());
    }
}
