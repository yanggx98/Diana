//! Cursor motion over text: graphemes, words, lines and UTF-16 offsets for the input method.
//!
//! All offsets are byte offsets and are clamped to `0..=text.len()`.

use std::ops::Range;

use unicode_segmentation::UnicodeSegmentation;

/// Start of the grapheme before `idx`.
pub fn prev_grapheme(text: &str, idx: usize) -> usize {
    let idx = idx.min(text.len());
    text.grapheme_indices(true)
        .map(|(i, _)| i)
        .take_while(|&i| i < idx)
        .last()
        .unwrap_or(0)
}

/// End of the grapheme at `idx`.
pub fn next_grapheme(text: &str, idx: usize) -> usize {
    let idx = idx.min(text.len());
    text.grapheme_indices(true)
        .map(|(i, g)| i + g.len())
        .find(|&end| end > idx)
        .unwrap_or(text.len())
}

fn is_wordlike(segment: &str) -> bool {
    segment.chars().any(char::is_alphanumeric)
}

/// Start of the word before `idx`, skipping spaces and punctuation.
pub fn prev_word(text: &str, idx: usize) -> usize {
    let idx = idx.min(text.len());
    text.split_word_bound_indices()
        .take_while(|&(i, _)| i < idx)
        .filter(|&(_, s)| is_wordlike(s))
        .last()
        .map_or(0, |(i, _)| i)
}

/// End of the word after `idx`, skipping spaces and punctuation.
pub fn next_word(text: &str, idx: usize) -> usize {
    let idx = idx.min(text.len());
    text.split_word_bound_indices()
        .map(|(i, s)| (i, i + s.len(), s))
        .find(|&(_, end, s)| end > idx && is_wordlike(s))
        .map_or(text.len(), |(_, end, _)| end)
}

/// The word, or the run of spaces / punctuation, containing `idx`.
pub fn word_range_at(text: &str, idx: usize) -> Range<usize> {
    let idx = idx.min(text.len());
    text.split_word_bound_indices()
        .map(|(i, s)| i..i + s.len())
        .find(|r| idx < r.end)
        .unwrap_or(text.len()..text.len())
}

/// The hard line containing `idx`, without its `\n`.
pub fn line_range(text: &str, idx: usize) -> Range<usize> {
    let idx = text.floor_char_boundary(idx);
    let start = text[..idx].rfind('\n').map_or(0, |i| i + 1);
    let end = text[idx..].find('\n').map_or(text.len(), |i| idx + i);
    start..end
}

/// UTF-16 offset of a byte offset.
pub fn utf16_from_byte(text: &str, byte: usize) -> usize {
    let byte = byte.min(text.len());
    text.char_indices()
        .take_while(|&(i, _)| i < byte)
        .map(|(_, c)| c.len_utf16())
        .sum()
}

/// Byte offset of a UTF-16 offset; one inside a surrogate pair maps to the char's start.
pub fn byte_from_utf16(text: &str, utf16: usize) -> usize {
    let mut units = 0;
    for (i, c) in text.char_indices() {
        if units + c.len_utf16() > utf16 {
            return i;
        }
        units += c.len_utf16();
    }
    text.len()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grapheme_moves_over_emoji_and_combining() {
        // thumbs up + skin tone is one grapheme (8 bytes); e + combining acute is another
        let t = "a👍🏽e\u{301}";
        let emoji_end = 1 + "👍🏽".len();
        assert_eq!(next_grapheme(t, 1), emoji_end);
        assert_eq!(prev_grapheme(t, emoji_end), 1);
        assert_eq!(prev_grapheme(t, t.len()), emoji_end);
        assert_eq!(next_grapheme(t, emoji_end), t.len());
        assert_eq!(prev_grapheme(t, 0), 0);
        assert_eq!(next_grapheme(t, t.len()), t.len());
    }

    #[test]
    fn word_moves_ascii() {
        let t = "hello  world";
        assert_eq!(next_word(t, 0), 5);
        assert_eq!(next_word(t, 5), 12);
        assert_eq!(prev_word(t, 12), 7);
        assert_eq!(prev_word(t, 7), 0);
    }

    #[test]
    fn word_moves_cjk_make_progress() {
        let t = "你好，世界";
        let mut at = 0;
        let mut steps = 0;
        while at < t.len() {
            let next = next_word(t, at);
            assert!(next > at && t.is_char_boundary(next));
            at = next;
            steps += 1;
            assert!(steps <= t.chars().count());
        }
        while at > 0 {
            let prev = prev_word(t, at);
            assert!(prev < at && t.is_char_boundary(prev));
            at = prev;
        }
    }

    #[test]
    fn word_range_at_selects_word_and_gap() {
        assert_eq!(word_range_at("foo bar", 5), 4..7);
        assert_eq!(word_range_at("foo  bar", 4), 3..5);
    }

    #[test]
    fn line_range_excludes_newline() {
        assert_eq!(line_range("ab\ncd\n", 4), 3..5);
        assert_eq!(line_range("ab\n", 3), 3..3);
        assert_eq!(line_range("", 0), 0..0);
        // An index inside a multi-byte UTF-8 character snaps to its boundary instead of panicking.
        let cjk = "第一行\n测试。";
        let inside_period = cjk.len() - 1;
        assert!(!cjk.is_char_boundary(inside_period));
        assert_eq!(line_range(cjk, inside_period), "第一行\n".len()..cjk.len());
    }

    #[test]
    fn utf16_round_trip() {
        let t = "a😀b";
        assert_eq!(utf16_from_byte(t, 5), 3);
        assert_eq!(byte_from_utf16(t, 3), 5);
        // the middle of the surrogate pair maps back to the char start
        assert_eq!(byte_from_utf16(t, 2), 1);
        assert_eq!(utf16_from_byte(t, t.len()), 4);
        assert_eq!(byte_from_utf16(t, 99), t.len());
    }
}
