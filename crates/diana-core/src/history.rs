//! Undo and redo with coalescing of consecutive typing.

use std::{
    ops::Range,
    time::{Duration, Instant},
};

use crate::{Buffer, Edit, Selection};

/// Edits of the same kind closer together than this share one undo step.
pub const COALESCE: Duration = Duration::from_millis(1000);
/// Most undo steps kept.
const LIMIT: usize = 200;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EditKind {
    /// Typing. Adjacent typing within [`COALESCE`] is one undo step.
    Insert,
    /// Backspace / delete. Likewise coalesced.
    Delete,
    /// Paste, cut, newline, IME commit and so on: always its own step.
    Other,
}

#[derive(Clone, Debug)]
struct Entry {
    edits: Vec<Edit>,
    before: Selection,
    after: Selection,
    kind: EditKind,
    at: Instant,
}

/// Undo and redo stacks.
#[derive(Debug, Default)]
pub struct History {
    undo: Vec<Entry>,
    pub(crate) return_drop: Option<crate::block_edit::ReturnDrop>,
    redo: Vec<Entry>,
    /// Set by `break_group`, undo and redo: the next record starts a new entry.
    closed: bool,
}

impl History {
    pub fn new() -> Self {
        Self::default()
    }

    pub(crate) fn last_single_edit(&self) -> Option<&Edit> {
        match self.undo.last()?.edits.as_slice() {
            [edit] => Some(edit),
            _ => None,
        }
    }

    /// Records an edit that has already been applied to the buffer.
    pub fn record(
        &mut self,
        edit: Edit,
        before: Selection,
        after: Selection,
        kind: EditKind,
        now: Instant,
    ) {
        self.return_drop = None;
        self.redo.clear();
        let joins = kind != EditKind::Other
            && !self.closed
            && self.undo.last().is_some_and(|last| {
                last.kind == kind
                    && last.after == before
                    && now.saturating_duration_since(last.at) <= COALESCE
            });
        if joins && let Some(last) = self.undo.last_mut() {
            last.edits.push(edit);
            last.after = after;
            last.at = now;
        } else {
            self.undo.push(Entry {
                edits: vec![edit],
                before,
                after,
                kind,
                at: now,
            });
            if self.undo.len() > LIMIT {
                self.undo.remove(0);
            }
        }
        self.closed = false;
    }

    /// Adds an edit to the last entry (one input-method composition is one step).
    pub fn extend_last(&mut self, edit: Edit, after: Selection) {
        self.return_drop = None;
        if let Some(last) = self.undo.last_mut() {
            last.edits.push(edit);
            last.after = after;
        }
    }

    /// The next record starts a new entry (call when the caret moves).
    pub fn break_group(&mut self) {
        self.closed = true;
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    pub fn clear(&mut self) {
        self.undo.clear();
        self.return_drop = None;
        self.redo.clear();
        self.closed = false;
    }

    /// Undoes the last entry; returns the selection from before it.
    pub fn undo(&mut self, buffer: &mut Buffer) -> Option<Selection> {
        self.undo_with_range(buffer).map(|(selection, _)| selection)
    }

    /// Undoes the last entry; returns the restored selection and the affected byte range in the
    /// resulting buffer.
    pub fn undo_with_range(&mut self, buffer: &mut Buffer) -> Option<(Selection, Range<usize>)> {
        let entry = self.undo.pop()?;
        self.return_drop = None;
        let mut span: Option<(usize, usize)> = None;
        for edit in entry.edits.iter().rev() {
            let inv = edit.inverse();
            buffer.apply(&inv);
            span = Some(accumulate_span(span, &inv));
        }
        let selection = entry.before;
        let range = span
            .map(|(lo, hi)| lo..hi)
            .unwrap_or_else(|| selection.range());
        self.redo.push(entry);
        self.closed = true;
        Some((selection, range))
    }

    /// Redoes the last undone entry; returns the selection from after it.
    pub fn redo(&mut self, buffer: &mut Buffer) -> Option<Selection> {
        self.redo_with_range(buffer).map(|(selection, _)| selection)
    }

    /// Redoes the last undone entry; returns the restored selection and the affected byte range
    /// in the resulting buffer.
    pub fn redo_with_range(&mut self, buffer: &mut Buffer) -> Option<(Selection, Range<usize>)> {
        let entry = self.redo.pop()?;
        self.return_drop = None;
        let mut span: Option<(usize, usize)> = None;
        for edit in &entry.edits {
            buffer.apply(edit);
            span = Some(accumulate_span(span, edit));
        }
        let selection = entry.after;
        let range = span
            .map(|(lo, hi)| lo..hi)
            .unwrap_or_else(|| selection.range());
        self.undo.push(entry);
        self.closed = true;
        Some((selection, range))
    }
}

fn accumulate_span(prev: Option<(usize, usize)>, edit: &Edit) -> (usize, usize) {
    let old_start = edit.range.start;
    let old_end = edit.range.end;
    let new_end = old_start + edit.new.len();
    let Some((lo, hi)) = prev else {
        return (old_start, new_end);
    };
    let shift = |pos: usize, is_end: bool| -> usize {
        if pos >= old_end {
            pos - old_end + new_end
        } else if pos > old_start {
            if is_end { new_end } else { old_start }
        } else {
            pos
        }
    };
    (
        shift(lo, false).min(old_start),
        shift(hi, true).max(new_end),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    /// Types `text` at the end of the buffer through the history.
    fn type_at(b: &mut Buffer, h: &mut History, text: &str, kind: EditKind, at: Instant) {
        let start = b.len();
        let before = Selection::caret(start);
        let edit = b.replace(start..start, text);
        h.record(edit, before, Selection::caret(b.len()), kind, at);
    }

    fn ms(base: Instant, n: u64) -> Instant {
        base + Duration::from_millis(n)
    }

    #[test]
    fn undo_redo_round_trip() {
        let (mut b, mut h, t0) = (Buffer::new(""), History::new(), Instant::now());
        type_at(&mut b, &mut h, "a", EditKind::Insert, t0);
        type_at(&mut b, &mut h, "b", EditKind::Insert, ms(t0, 500));
        assert!(h.undo(&mut b).is_some());
        assert_eq!(b.as_str(), "");
        assert!(h.undo(&mut b).is_none());
        assert!(h.redo(&mut b).is_some());
        assert_eq!(b.as_str(), "ab");
    }

    #[test]
    fn typing_after_gap_is_new_entry() {
        let (mut b, mut h, t0) = (Buffer::new(""), History::new(), Instant::now());
        type_at(&mut b, &mut h, "a", EditKind::Insert, t0);
        type_at(&mut b, &mut h, "b", EditKind::Insert, ms(t0, 1500));
        h.undo(&mut b);
        assert_eq!(b.as_str(), "a");
        h.undo(&mut b);
        assert_eq!(b.as_str(), "");
    }

    #[test]
    fn other_kind_never_joins() {
        let (mut b, mut h, t0) = (Buffer::new(""), History::new(), Instant::now());
        type_at(&mut b, &mut h, "a", EditKind::Other, t0);
        type_at(&mut b, &mut h, "b", EditKind::Other, ms(t0, 10));
        h.undo(&mut b);
        assert_eq!(b.as_str(), "a");
    }

    #[test]
    fn break_group_splits_typing() {
        let (mut b, mut h, t0) = (Buffer::new(""), History::new(), Instant::now());
        type_at(&mut b, &mut h, "a", EditKind::Insert, t0);
        h.break_group();
        type_at(&mut b, &mut h, "b", EditKind::Insert, ms(t0, 10));
        h.undo(&mut b);
        assert_eq!(b.as_str(), "a");
    }

    #[test]
    fn non_adjacent_typing_is_new_entry() {
        let (mut b, mut h, t0) = (Buffer::new("xy"), History::new(), Instant::now());
        let e = b.replace(0..0, "a");
        h.record(
            e,
            Selection::caret(0),
            Selection::caret(1),
            EditKind::Insert,
            t0,
        );
        // the caret was moved elsewhere: this edit starts at 3, not at the previous caret
        let e = b.replace(3..3, "b");
        h.record(
            e,
            Selection::caret(3),
            Selection::caret(4),
            EditKind::Insert,
            ms(t0, 10),
        );
        h.undo(&mut b);
        assert_eq!(b.as_str(), "axy");
    }

    #[test]
    fn new_edit_clears_redo() {
        let (mut b, mut h, t0) = (Buffer::new(""), History::new(), Instant::now());
        type_at(&mut b, &mut h, "a", EditKind::Other, t0);
        h.undo(&mut b);
        assert!(h.can_redo());
        type_at(&mut b, &mut h, "b", EditKind::Other, ms(t0, 10));
        assert!(!h.can_redo());
    }

    #[test]
    fn extend_last_undoes_as_one() {
        let (mut b, mut h, t0) = (Buffer::new(""), History::new(), Instant::now());
        type_at(&mut b, &mut h, "n", EditKind::Other, t0);
        let e = b.replace(0..1, "ni");
        h.extend_last(e, Selection::caret(2));
        let e = b.replace(0..2, "你");
        h.extend_last(e, Selection::caret(3));
        h.undo(&mut b);
        assert_eq!(b.as_str(), "");
        h.redo(&mut b);
        assert_eq!(b.as_str(), "你");
    }

    #[test]
    fn depth_is_capped_at_200() {
        let (mut b, mut h, t0) = (Buffer::new(""), History::new(), Instant::now());
        for i in 0..250 {
            type_at(&mut b, &mut h, "x", EditKind::Other, ms(t0, i));
        }
        let mut undone = 0;
        while h.undo(&mut b).is_some() {
            undone += 1;
        }
        assert_eq!(undone, 200);
    }

    #[test]
    fn undo_returns_selection_before() {
        let (mut b, mut h, t0) = (Buffer::new("abc"), History::new(), Instant::now());
        let e = b.replace(1..3, "");
        h.record(
            e,
            Selection { anchor: 1, head: 3 },
            Selection::caret(1),
            EditKind::Other,
            t0,
        );
        assert_eq!(h.undo(&mut b), Some(Selection { anchor: 1, head: 3 }));
        assert_eq!(b.as_str(), "abc");
        assert_eq!(h.redo(&mut b), Some(Selection::caret(1)));
    }
}
