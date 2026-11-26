//! Pure text-field logic with no GPUI types, so it can be unit tested: password masking,
//! undo history, length limits, line math and scroll clamping.

use std::ops::Range;
use std::time::{Duration, Instant};

use unicode_segmentation::UnicodeSegmentation;

// ---------------------------------------------------------------------------------------
// Password masking
// ---------------------------------------------------------------------------------------

/// The character drawn for every grapheme of a password.
pub const MASK: char = '•';

/// `content` with every grapheme replaced by [`MASK`].
pub fn masked(content: &str) -> String {
    content.graphemes(true).map(|_| MASK).collect()
}

/// Byte index in the masked text for a byte `index` in `content`.
pub fn to_display_index(content: &str, index: usize) -> usize {
    let before = content
        .grapheme_indices(true)
        .take_while(|(i, _)| *i < index)
        .count();
    before * MASK.len_utf8()
}

/// Byte index in `content` for a byte index in the masked text.
pub fn from_display_index(content: &str, display: usize) -> usize {
    let n = display / MASK.len_utf8();
    content
        .grapheme_indices(true)
        .nth(n)
        .map(|(i, _)| i)
        .unwrap_or(content.len())
}

// ---------------------------------------------------------------------------------------
// Length limits and single-line sanitising
// ---------------------------------------------------------------------------------------

/// Number of user-perceived characters (grapheme clusters).
pub fn char_count(s: &str) -> usize {
    s.graphemes(true).count()
}

/// The part of `insert` that still fits when `existing` characters are already present and at
/// most `max` are allowed (`None` = unlimited).
pub fn fit_to_limit(existing: usize, insert: &str, max: Option<usize>) -> &str {
    let Some(max) = max else { return insert };
    let room = max.saturating_sub(existing);
    match insert.grapheme_indices(true).nth(room) {
        Some((cut, _)) => &insert[..cut],
        None => insert,
    }
}

/// Newlines become spaces (`\r\n` counts as one), for single-line fields.
pub fn single_line(s: &str) -> String {
    s.replace("\r\n", " ").replace(['\n', '\r'], " ")
}

/// Normalises line endings to `\n` (for multi-line paste).
pub fn normalize_newlines(s: &str) -> String {
    s.replace("\r\n", "\n").replace('\r', "\n")
}

// ---------------------------------------------------------------------------------------
// Lines
// ---------------------------------------------------------------------------------------

/// The hard line (between `\n`s) containing `offset`, as a byte range without the newline.
pub fn line_range(text: &str, offset: usize) -> Range<usize> {
    let offset = offset.min(text.len());
    let start = text[..offset].rfind('\n').map_or(0, |i| i + 1);
    let end = text[offset..].find('\n').map_or(text.len(), |i| offset + i);
    start..end
}

// ---------------------------------------------------------------------------------------
// Scrolling
// ---------------------------------------------------------------------------------------

/// New scroll offset (px) that keeps `[start, end]` inside a viewport of `viewport` px, moving
/// as little as possible, clamped to `0..=max_scroll`.
pub fn scroll_to_reveal(scroll: f32, start: f32, end: f32, viewport: f32, max_scroll: f32) -> f32 {
    let mut s = scroll;
    if start < s {
        s = start;
    } else if end > s + viewport {
        s = end - viewport;
    }
    s.clamp(0.0, max_scroll.max(0.0))
}

// ---------------------------------------------------------------------------------------
// Undo / redo
// ---------------------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Snapshot {
    pub text: String,
    pub selection: Range<usize>,
    pub reversed: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EditKind {
    /// Typing. Consecutive typing within [`COALESCE`] is one undo step.
    Insert,
    /// Backspace / delete. Likewise coalesced.
    Delete,
    /// Paste, cut, newline, IME commit… always its own undo step.
    Other,
}

/// Edits of the same kind closer together than this share one undo step.
pub const COALESCE: Duration = Duration::from_millis(1000);
const LIMIT: usize = 200;

#[derive(Default, Debug)]
pub struct History {
    undo: Vec<Snapshot>,
    redo: Vec<Snapshot>,
    last: Option<(EditKind, Instant)>,
}

impl History {
    /// Call *before* applying an edit, with the state about to be replaced.
    pub fn record(&mut self, before: Snapshot, kind: EditKind, now: Instant) {
        let joins_previous = kind != EditKind::Other
            && !self.undo.is_empty()
            && self
                .last
                .is_some_and(|(k, t)| k == kind && now.saturating_duration_since(t) < COALESCE);
        if !joins_previous {
            self.undo.push(before);
            if self.undo.len() > LIMIT {
                self.undo.remove(0);
            }
        }
        self.redo.clear();
        self.last = Some((kind, now));
    }

    /// Returns the state to restore; `current` is kept for redo.
    pub fn undo(&mut self, current: Snapshot) -> Option<Snapshot> {
        let previous = self.undo.pop()?;
        self.redo.push(current);
        self.last = None;
        Some(previous)
    }

    pub fn redo(&mut self, current: Snapshot) -> Option<Snapshot> {
        let next = self.redo.pop()?;
        self.undo.push(current);
        self.last = None;
        Some(next)
    }

    pub fn clear(&mut self) {
        self.undo.clear();
        self.redo.clear();
        self.last = None;
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }
    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn masking_maps_indices_both_ways() {
        let s = "aé😀b"; // 1 + 2 + 4 + 1 bytes, 4 graphemes
        assert_eq!(masked(s), "••••");
        let step = MASK.len_utf8();
        for (n, (i, _)) in s.grapheme_indices(true).enumerate() {
            assert_eq!(to_display_index(s, i), n * step);
            assert_eq!(from_display_index(s, n * step), i);
        }
        assert_eq!(to_display_index(s, s.len()), 4 * step);
        assert_eq!(from_display_index(s, 4 * step), s.len());
        assert_eq!(from_display_index(s, 99), s.len()); // clamps
    }

    #[test]
    fn masking_counts_a_combined_emoji_as_one_character() {
        let family = "👨‍👩‍👧"; // one grapheme, many scalars
        assert_eq!(char_count(family), 1);
        assert_eq!(masked(family), "•");
    }

    #[test]
    fn length_limit_counts_characters_not_bytes() {
        assert_eq!(fit_to_limit(0, "hello", None), "hello");
        assert_eq!(fit_to_limit(3, "hello", Some(5)), "he");
        assert_eq!(fit_to_limit(5, "x", Some(5)), "");
        assert_eq!(fit_to_limit(9, "x", Some(5)), ""); // already over: nothing fits
        assert_eq!(fit_to_limit(0, "你好世界", Some(2)), "你好");
        // never splits a grapheme
        assert_eq!(fit_to_limit(0, "e\u{301}x", Some(1)), "e\u{301}");
    }

    #[test]
    fn newline_handling() {
        assert_eq!(single_line("a\nb\r\nc\rd"), "a b c d");
        assert_eq!(normalize_newlines("a\r\nb\rc\nd"), "a\nb\nc\nd");
    }

    #[test]
    fn hard_line_ranges() {
        let t = "one\ntwo\n\nfour";
        assert_eq!(line_range(t, 0), 0..3);
        assert_eq!(line_range(t, 3), 0..3); // at the newline: still the line it ends
        assert_eq!(line_range(t, 5), 4..7);
        assert_eq!(line_range(t, 8), 8..8); // the empty line
        assert_eq!(line_range(t, t.len()), 9..13);
        assert_eq!(line_range("", 0), 0..0);
        assert_eq!(line_range("abc", 99), 0..3); // out of range is clamped
    }

    #[test]
    fn scroll_moves_only_as_much_as_needed() {
        // already visible: unchanged
        assert_eq!(scroll_to_reveal(10.0, 20.0, 22.0, 100.0, 500.0), 10.0);
        // caret right of the viewport: its right edge lands on the right edge
        assert_eq!(scroll_to_reveal(0.0, 118.0, 120.0, 100.0, 500.0), 20.0);
        // caret left of the viewport: its left edge lands on the left edge
        assert_eq!(scroll_to_reveal(50.0, 30.0, 32.0, 100.0, 500.0), 30.0);
        // clamped
        assert_eq!(scroll_to_reveal(0.0, 118.0, 120.0, 100.0, 5.0), 5.0);
        assert_eq!(scroll_to_reveal(0.0, 0.0, 2.0, 100.0, -3.0), 0.0);
    }

    fn snap(text: &str) -> Snapshot {
        Snapshot {
            text: text.into(),
            selection: text.len()..text.len(),
            reversed: false,
        }
    }

    #[test]
    fn typing_in_a_burst_is_one_undo_step() {
        let t0 = Instant::now();
        let mut h = History::default();
        h.record(snap(""), EditKind::Insert, t0);
        h.record(snap("a"), EditKind::Insert, t0 + Duration::from_millis(100));
        h.record(
            snap("ab"),
            EditKind::Insert,
            t0 + Duration::from_millis(250),
        );
        // one undo returns to the state before the whole burst
        assert_eq!(h.undo(snap("abc")), Some(snap("")));
        assert!(!h.can_undo());
        assert_eq!(h.redo(snap("")), Some(snap("abc")));
    }

    #[test]
    fn a_pause_starts_a_new_undo_step() {
        let t0 = Instant::now();
        let mut h = History::default();
        h.record(snap(""), EditKind::Insert, t0);
        h.record(
            snap("a"),
            EditKind::Insert,
            t0 + COALESCE + Duration::from_millis(1),
        );
        assert_eq!(h.undo(snap("ab")), Some(snap("a")));
        assert_eq!(h.undo(snap("a")), Some(snap("")));
    }

    #[test]
    fn switching_kind_or_using_other_never_coalesces() {
        let t0 = Instant::now();
        let mut h = History::default();
        h.record(snap(""), EditKind::Insert, t0);
        h.record(snap("a"), EditKind::Delete, t0 + Duration::from_millis(10));
        h.record(snap(""), EditKind::Other, t0 + Duration::from_millis(20)); // paste
        h.record(snap("p"), EditKind::Other, t0 + Duration::from_millis(30)); // another paste
        let mut steps = 0;
        let mut cur = snap("pp");
        while let Some(prev) = h.undo(cur.clone()) {
            cur = prev;
            steps += 1;
        }
        assert_eq!(steps, 4);
    }

    #[test]
    fn a_new_edit_clears_redo() {
        let t0 = Instant::now();
        let mut h = History::default();
        h.record(snap(""), EditKind::Other, t0);
        h.undo(snap("a"));
        assert!(h.can_redo());
        h.record(snap(""), EditKind::Other, t0 + Duration::from_secs(5));
        assert!(!h.can_redo());
    }

    #[test]
    fn undo_and_redo_on_empty_history_are_none() {
        let mut h = History::default();
        assert_eq!(h.undo(snap("x")), None);
        assert_eq!(h.redo(snap("x")), None);
    }

    #[test]
    fn history_is_bounded() {
        let t0 = Instant::now();
        let mut h = History::default();
        for i in 0..(LIMIT + 50) {
            h.record(snap(&i.to_string()), EditKind::Other, t0);
        }
        let mut n = 0;
        let mut cur = snap("end");
        while let Some(p) = h.undo(cur) {
            cur = p;
            n += 1;
        }
        assert_eq!(n, LIMIT);
    }
}
