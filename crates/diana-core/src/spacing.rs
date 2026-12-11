//! Automatic spacing between CJK characters and ASCII letters/digits ("Pangu spacing").
//!
//! Pure text logic with no UI dependencies. Supports both input-time spacing adjustment
//! ([`adjust_input`]) and whole-document / selection formatting ([`format_spacing`]), while
//! skipping Markdown syntax regions where inserting spaces would break meaning (front matter,
//! code blocks, inline code, URLs, images, tags, math, HTML tags, rules, table delimiters).

use std::ops::Range;

use crate::{
    FormatEdit, Selection,
    markdown::{Span, SpanKind},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CharClass {
    Cjk,
    Alnum,
    Other,
}

/// Whether `c` is a CJK ideograph, Kana, Hangul, or Bopomofo character (excluding full-width
/// punctuation, which already carries its own visual whitespace).
pub fn is_cjk(c: char) -> bool {
    matches!(
        c as u32,
        0x3040..=0x309F // Hiragana
        | 0x30A0..=0x30FF // Katakana
        | 0x31F0..=0x31FF // Katakana Phonetic Extensions
        | 0x3105..=0x312F // Bopomofo
        | 0x3400..=0x4DBF // CJK Unified Ideographs Extension A
        | 0x4E00..=0x9FFF // CJK Unified Ideographs
        | 0xF900..=0xFAFF // CJK Compatibility Ideographs
        | 0x1100..=0x11FF // Hangul Jamo
        | 0x3130..=0x318F // Hangul Compatibility Jamo
        | 0xAC00..=0xD7AF // Hangul Syllables
        | 0x20000..=0x2EBEF // CJK Unified Ideographs Extensions B-F
        | 0x2F800..=0x2FA1F // CJK Compatibility Ideographs Supplement
        | 0x30000..=0x323AF // CJK Unified Ideographs Extensions G-I
    )
}

fn classify(c: char) -> CharClass {
    if c.is_ascii_alphanumeric() {
        CharClass::Alnum
    } else if is_cjk(c) {
        CharClass::Cjk
    } else {
        CharClass::Other
    }
}

/// Whether a space belongs between `left` and `right`.
pub fn needs_space(left: char, right: char) -> bool {
    matches!(
        (classify(left), classify(right)),
        (CharClass::Cjk, CharClass::Alnum) | (CharClass::Alnum, CharClass::Cjk)
    )
}

/// Result of [`adjust_input`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InputAdjustment {
    /// Text to insert in place of `replace_range`.
    pub text: String,
    /// Byte offset inside `text` where the caret should land after insertion.
    pub caret_offset: usize,
    /// Whether at least one space was inserted.
    pub spaced: bool,
}

/// Result of [`format_spacing`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FormatSpacingResult {
    pub edit: FormatEdit,
    /// Number of spaces inserted.
    pub insertions: usize,
}

/// Adjusts `new_text` about to replace `replace_range` in `doc_text`, inserting spaces at
/// CJK ↔ ASCII letter/digit boundaries (inside `new_text` and at its left/right edges) unless
/// the edit falls inside an excluded Markdown region.
pub fn adjust_input(
    doc_text: &str,
    spans: &[Span],
    replace_range: Range<usize>,
    new_text: &str,
) -> InputAdjustment {
    let unchanged = || InputAdjustment {
        text: new_text.to_owned(),
        caret_offset: new_text.len(),
        spaced: false,
    };

    if new_text.is_empty()
        || new_text.contains('\n')
        || new_text.contains('\r')
        || replace_range.start > doc_text.len()
        || replace_range.end > doc_text.len()
        || !doc_text.is_char_boundary(replace_range.start)
        || !doc_text.is_char_boundary(replace_range.end)
    {
        return unchanged();
    }

    let excluded = excluded_ranges(doc_text, spans);
    if is_excluded_for_input(&excluded, spans, replace_range.start) {
        return unchanged();
    }

    let prev_char = doc_text[..replace_range.start].chars().next_back();
    let next_char = doc_text[replace_range.end..].chars().next();

    if in_unclosed_syntax_before(doc_text, replace_range.start) {
        // When closing an unclosed inline code span right before a CJK character (e.g.
        // `` `rust|语言 `` + `` ` ``), insert a trailing space after the closing backtick.
        if new_text == "`"
            && unclosed_backticks_before(doc_text, replace_range.start)
            && next_char.is_some_and(is_cjk)
            && !is_excluded_point(&excluded, replace_range.end)
        {
            return InputAdjustment {
                text: "` ".to_owned(),
                caret_offset: 1,
                spaced: true,
            };
        }
        return unchanged();
    }

    let mut out = String::with_capacity(new_text.len() + 2);
    let mut spaced = false;

    let mut chars = new_text.chars();
    let Some(first) = chars.next() else {
        return unchanged();
    };

    let prev_ends_inline_code = spans
        .iter()
        .any(|s| s.kind == SpanKind::Code && s.range.end == replace_range.start);
    let need_left_space = prev_char.is_some_and(|p| {
        needs_space(p, first)
            || (is_cjk(p) && first == '`')
            || (prev_ends_inline_code && is_cjk(first))
    });
    if need_left_space {
        out.push(' ');
        spaced = true;
    }
    out.push(first);

    let mut last = first;
    let mut in_code_chunk = first == '`';
    for ch in chars {
        if ch == '`' {
            if !in_code_chunk && is_cjk(last) {
                out.push(' ');
                spaced = true;
            }
            in_code_chunk = !in_code_chunk;
            out.push(ch);
            last = ch;
            continue;
        }
        if !in_code_chunk && (needs_space(last, ch) || (last == '`' && is_cjk(ch))) {
            out.push(' ');
            spaced = true;
        }
        out.push(ch);
        last = ch;
    }

    let caret_offset = out.len();
    let next_starts_inline_code = spans
        .iter()
        .any(|s| s.kind == SpanKind::Code && s.range.start == replace_range.end);
    let need_right_space = next_char.is_some_and(|n| {
        (needs_space(last, n) && !is_excluded_point(&excluded, replace_range.end))
            || (!in_code_chunk
                && last == '`'
                && is_cjk(n)
                && !is_excluded_point(&excluded, replace_range.end))
            || (is_cjk(last) && next_starts_inline_code)
    });
    if need_right_space {
        out.push(' ');
        spaced = true;
    }

    InputAdjustment {
        text: out,
        caret_offset,
        spaced,
    }
}

/// Formats CJK ↔ ASCII letter/digit spacing in `selection` (when non-empty) or the whole
/// document (when `selection` is empty). Returns `None` if no spaces need to be inserted.
pub fn format_spacing(
    text: &str,
    spans: &[Span],
    selection: Selection,
) -> Option<FormatSpacingResult> {
    let target = if selection.is_empty() {
        0..text.len()
    } else {
        selection.range()
    };
    if target.start > text.len()
        || target.end > text.len()
        || !text.is_char_boundary(target.start)
        || !text.is_char_boundary(target.end)
    {
        return None;
    }

    let excluded = excluded_ranges(text, spans);
    let mut insertions = Vec::new();
    let mut prev: Option<(usize, char)> = None;

    for (rel, ch) in text[target.clone()].char_indices() {
        let abs = target.start + rel;
        if let Some((prev_abs, prev_ch)) = prev
            && needs_space(prev_ch, ch)
            && !is_excluded_point(&excluded, prev_abs)
            && !is_excluded_point(&excluded, abs)
        {
            insertions.push(abs);
        }
        prev = Some((abs, ch));
    }

    // Also insert spaces around inline code spans (`...`) when adjacent to CJK characters,
    // without touching the contents inside the code span.
    for span in spans {
        if span.kind != SpanKind::Code || span.range.is_empty() {
            continue;
        }
        if span.range.start > target.start
            && span.range.start < target.end
            && let Some(prev_ch) = text[..span.range.start].chars().next_back()
            && is_cjk(prev_ch)
        {
            let prev_abs = span.range.start - prev_ch.len_utf8();
            if !is_excluded_point(&excluded, prev_abs) {
                insertions.push(span.range.start);
            }
        }
        if span.range.end > target.start
            && span.range.end < target.end
            && let Some(next_ch) = text[span.range.end..].chars().next()
            && is_cjk(next_ch)
            && !is_excluded_point(&excluded, span.range.end)
        {
            insertions.push(span.range.end);
        }
    }

    if insertions.is_empty() {
        return None;
    }
    insertions.sort_unstable();
    insertions.dedup();

    let mut replacement = String::with_capacity(target.len() + insertions.len());
    let mut cursor = target.start;
    for &pos in &insertions {
        replacement.push_str(&text[cursor..pos]);
        replacement.push(' ');
        cursor = pos;
    }
    replacement.push_str(&text[cursor..target.end]);

    let shift = |offset: usize| -> usize {
        if offset <= target.start {
            offset
        } else if offset >= target.end {
            offset + insertions.len()
        } else {
            offset + insertions.partition_point(|&p| p <= offset)
        }
    };

    let new_selection = if selection.is_empty() {
        Selection::caret(shift(selection.head))
    } else {
        Selection {
            anchor: shift(selection.anchor),
            head: shift(selection.head),
        }
    };

    Some(FormatSpacingResult {
        edit: FormatEdit {
            range: target,
            replacement,
            selection: new_selection,
        },
        insertions: insertions.len(),
    })
}

/// Sorted, merged byte ranges in `text` that spacing must never touch.
fn excluded_ranges(text: &str, spans: &[Span]) -> Vec<Range<usize>> {
    let mut ranges = Vec::new();

    for span in spans {
        match span.kind {
            SpanKind::FrontMatter
            | SpanKind::CodeBlock
            | SpanKind::Code
            | SpanKind::Image
            | SpanKind::Tag
            | SpanKind::TableDelimiter
            | SpanKind::Rule => {
                if !span.range.is_empty() {
                    ranges.push(span.range.clone());
                }
            }
            SpanKind::Link => {
                // Keep visible link text eligible; exclude `[` and `](url)` / `][ref]`.
                for m in &span.markers {
                    if !m.range.is_empty() {
                        ranges.push(m.range.clone());
                    }
                }
            }
            _ => {}
        }
    }

    merge_ranges(&mut ranges);

    // Secondary scans on non-excluded regions: math, bare URLs, HTML tags, ref link defs.
    let mut extra = Vec::new();
    scan_math(text, &ranges, &mut extra);
    scan_urls(text, &ranges, &mut extra);
    scan_html_tags(text, &ranges, &mut extra);
    scan_ref_defs(text, &ranges, &mut extra);

    if !extra.is_empty() {
        ranges.extend(extra);
        merge_ranges(&mut ranges);
    }

    ranges
}

fn merge_ranges(ranges: &mut Vec<Range<usize>>) {
    if ranges.len() <= 1 {
        return;
    }
    ranges.sort_unstable_by_key(|r| (r.start, r.end));
    let mut write = 0;
    for read in 1..ranges.len() {
        let next = ranges[read].clone();
        if next.start <= ranges[write].end {
            ranges[write].end = ranges[write].end.max(next.end);
        } else {
            write += 1;
            ranges[write] = next;
        }
    }
    ranges.truncate(write + 1);
}

fn is_excluded_point(excluded: &[Range<usize>], offset: usize) -> bool {
    let idx = excluded.partition_point(|r| r.end <= offset);
    excluded
        .get(idx)
        .is_some_and(|r| r.start <= offset && offset < r.end)
}

fn is_excluded_for_input(excluded: &[Range<usize>], spans: &[Span], offset: usize) -> bool {
    if is_excluded_point(excluded, offset) {
        return true;
    }
    // Typing right at the end of a `#tag` (e.g. `#Rust` + `笔记`) must not break the tag.
    spans
        .iter()
        .any(|s| s.kind == SpanKind::Tag && s.range.start <= offset && offset <= s.range.end)
}

fn unclosed_backticks_before(text: &str, offset: usize) -> bool {
    let line_start = text[..offset].rfind('\n').map_or(0, |i| i + 1);
    let prefix = &text[line_start..offset];
    let mut backticks = 0usize;
    let mut escaped = false;
    for ch in prefix.chars() {
        if escaped {
            escaped = false;
            continue;
        }
        match ch {
            '\\' => escaped = true,
            '`' => backticks += 1,
            _ => {}
        }
    }
    backticks % 2 == 1
}

/// Catches unclosed inline syntax right before `offset` on the same line (while the user is
/// still typing, before `pulldown_cmark` can see a closing delimiter):
/// - unclosed inline code backtick (odd number of unescaped `` ` `` on the line)
/// - unclosed math `$` (odd number of unescaped `$` on the line)
/// - active `#tag` prefix (e.g. `#Rust` before `offset`)
/// - active link destination `](...` without closing `)`
/// - active bare URL (`http://...` / `https://...`)
/// - active slash command (`/query` at line start or after whitespace)
fn in_unclosed_syntax_before(text: &str, offset: usize) -> bool {
    let line_start = text[..offset].rfind('\n').map_or(0, |i| i + 1);
    let prefix = &text[line_start..offset];

    // Odd count of unescaped backticks => inside unclosed inline code.
    let mut backticks = 0usize;
    let mut dollars = 0usize;
    let mut escaped = false;
    for ch in prefix.chars() {
        if escaped {
            escaped = false;
            continue;
        }
        match ch {
            '\\' => escaped = true,
            '`' => backticks += 1,
            '$' => dollars += 1,
            _ => {}
        }
    }
    if backticks % 2 == 1 || dollars % 2 == 1 {
        return true;
    }

    // Active `#tag`, `/slash`, or bare URL token immediately before the caret.
    let token_start = prefix
        .rfind(|c: char| c.is_whitespace() || matches!(c, '(' | '[' | '{' | '<' | '"' | '\''))
        .map_or(0, |i| {
            i + prefix[i..].chars().next().map_or(1, char::len_utf8)
        });
    let token = &prefix[token_start..];
    if token.starts_with('#') && token.len() > 1 {
        return true;
    }
    if token.starts_with('/') && token.len() > 1 {
        return true;
    }
    if token.starts_with("http://") || token.starts_with("https://") || token.starts_with("mailto:")
    {
        return true;
    }

    // Inside an unclosed Markdown link destination `](...`
    if let Some(open) = prefix.rfind("](")
        && !prefix[open + 2..].contains(')')
    {
        return true;
    }

    false
}

/// Scans `$...$` and `$$...$$` math regions outside `base_excluded`.
fn scan_math(text: &str, base_excluded: &[Range<usize>], out: &mut Vec<Range<usize>>) {
    let bytes = text.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] != b'$'
            || is_excluded_point(base_excluded, i)
            || (i > 0 && bytes[i - 1] == b'\\')
        {
            i += 1;
            continue;
        }
        let delim_len = if bytes.get(i + 1) == Some(&b'$') {
            2
        } else {
            1
        };
        let start = i;
        i += delim_len;
        let mut found = None;
        let mut j = i;
        while j + delim_len <= bytes.len() {
            if delim_len == 1 && bytes[j] == b'\n' {
                break;
            }
            if bytes[j] == b'\\' {
                j += 2;
                continue;
            }
            if bytes[j] == b'$' && (delim_len == 1 || bytes.get(j + 1) == Some(&b'$')) {
                found = Some(j + delim_len);
                break;
            }
            j += 1;
        }
        if let Some(end) = found {
            out.push(start..end);
            i = end;
        }
    }
}

/// Scans bare URLs (`http://`, `https://`, `mailto:`) outside `base_excluded`.
fn scan_urls(text: &str, base_excluded: &[Range<usize>], out: &mut Vec<Range<usize>>) {
    for scheme in ["https://", "http://", "mailto:"] {
        let mut search_from = 0;
        while let Some(rel) = text[search_from..].find(scheme) {
            let start = search_from + rel;
            search_from = start + scheme.len();
            if is_excluded_point(base_excluded, start) {
                continue;
            }
            let rest = &text[start..];
            let end_rel = rest
                .find(|c: char| {
                    c.is_whitespace() || matches!(c, '<' | '>' | '"' | '\'' | ')' | ']')
                })
                .unwrap_or(rest.len());
            if end_rel > scheme.len() {
                out.push(start..start + end_rel);
                search_from = start + end_rel;
            }
        }
    }
}

/// Scans simple inline HTML tags (`<tag ...>`, `</tag>`, `<!-- ... -->`) outside `base_excluded`.
fn scan_html_tags(text: &str, base_excluded: &[Range<usize>], out: &mut Vec<Range<usize>>) {
    let bytes = text.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] != b'<' || is_excluded_point(base_excluded, i) {
            i += 1;
            continue;
        }
        if text[i..].starts_with("<!--")
            && let Some(close) = text[i + 4..].find("-->")
        {
            let end = i + 4 + close + 3;
            out.push(i..end);
            i = end;
            continue;
        }
        let next = bytes.get(i + 1).copied();
        let looks_like_tag = next.is_some_and(|b| b.is_ascii_alphabetic() || b == b'/');
        if looks_like_tag
            && let Some(rel_gt) = text[i + 1..].find(['>', '\n'])
            && bytes[i + 1 + rel_gt] == b'>'
        {
            let end = i + 1 + rel_gt + 1;
            out.push(i..end);
            i = end;
            continue;
        }
        i += 1;
    }
}

/// Scans Markdown reference link definitions (`[id]: url`) outside `base_excluded`.
fn scan_ref_defs(text: &str, base_excluded: &[Range<usize>], out: &mut Vec<Range<usize>>) {
    let mut line_start = 0;
    for line in text.split('\n') {
        let line_end = line_start + line.len();
        if !is_excluded_point(base_excluded, line_start) {
            let trimmed = line.trim_start_matches(' ');
            if line.len() - trimmed.len() <= 3
                && let Some(rest) = trimmed.strip_prefix('[')
                && let Some(close) = rest.find("]:")
                && close > 0
            {
                out.push(line_start..line_end);
            }
        }
        line_start = line_end + 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::markdown::parse;

    #[test]
    fn needs_space_cjk_and_alnum() {
        assert!(needs_space('中', 'R'));
        assert!(needs_space('t', '文'));
        assert!(needs_space('第', '1'));
        assert!(needs_space('1', '章'));
        assert!(needs_space('あ', 'a'));
        assert!(needs_space('한', '9'));

        assert!(!needs_space('，', 'R'));
        assert!(!needs_space('R', '。'));
        assert!(!needs_space('（', 'R'));
        assert!(!needs_space(' ', 'R'));
        assert!(!needs_space('中', '文'));
        assert!(!needs_space('a', '1'));
    }

    #[test]
    fn adjust_input_inserts_spaces_while_typing() {
        // Typing `R` after `使用`
        let doc = "使用";
        let spans = parse(doc);
        let adj = adjust_input(doc, &spans, doc.len()..doc.len(), "R");
        assert_eq!(adj.text, " R");
        assert_eq!(adj.caret_offset, 2);
        assert!(adj.spaced);

        // Typing `Rust` in the middle of `使用|语言`
        let doc = "使用语言";
        let spans = parse(doc);
        let mid = "使用".len();
        let adj = adjust_input(doc, &spans, mid..mid, "R");
        assert_eq!(adj.text, " R ");
        // Caret stays right after `R`, before the trailing space.
        assert_eq!(adj.caret_offset, 2);

        // Next keystroke `u` in `使用 R| 语言` adds no extra space
        let doc2 = "使用 R 语言";
        let spans2 = parse(doc2);
        let pos = "使用 R".len();
        let adj2 = adjust_input(doc2, &spans2, pos..pos, "u");
        assert_eq!(adj2.text, "u");
        assert_eq!(adj2.caret_offset, 1);
        assert!(!adj2.spaced);
    }

    #[test]
    fn adjust_input_handles_ime_phrase_commit() {
        let doc = "";
        let spans = parse(doc);
        let adj = adjust_input(doc, &spans, 0..0, "用Rust写第1个程序");
        assert_eq!(adj.text, "用 Rust 写第 1 个程序");
        assert_eq!(adj.caret_offset, adj.text.len());
        assert!(adj.spaced);
    }

    #[test]
    fn adjust_input_skips_code_tags_and_urls() {
        // Inside fenced code block
        let doc = "```rs\nlet x = \"中文\";\n```";
        let spans = parse(doc);
        let pos = doc.find("中文").unwrap();
        let adj = adjust_input(doc, &spans, pos..pos, "a");
        assert!(!adj.spaced);

        // Extending a `#tag`
        let doc = "#Rust";
        let spans = parse(doc);
        let adj = adjust_input(doc, &spans, doc.len()..doc.len(), "笔记");
        assert!(!adj.spaced);
        assert_eq!(adj.text, "笔记");

        // Inside unclosed inline code
        let doc = "`Rust";
        let spans = parse(doc);
        let adj = adjust_input(doc, &spans, doc.len()..doc.len(), "笔记");
        assert!(!adj.spaced);

        // Inside link destination
        let doc = "[链接](https://example.com/";
        let spans = parse(doc);
        let adj = adjust_input(doc, &spans, doc.len()..doc.len(), "中文");
        assert!(!adj.spaced);
    }

    #[test]
    fn format_spacing_whole_document_skips_protected_regions() {
        let doc = "\
---
title: Rust入门2026
---

# 如何运行第1个Rust程序

首先这是因为Rust的编译需要gcc环境，支持`msvc-build-tools`与 #Rust笔记。
访问[Rust官网](https://rust-lang.org/zh-CN)或https://example.com/中文，公式$x_1中文$不动。

```rust
let msg = \"Rust中文123\";
```
";
        let spans = parse(doc);
        let res = format_spacing(doc, &spans, Selection::caret(0)).unwrap();
        assert_eq!(
            res.edit.replacement,
            "\
---
title: Rust入门2026
---

# 如何运行第 1 个 Rust 程序

首先这是因为 Rust 的编译需要 gcc 环境，支持 `msvc-build-tools` 与 #Rust笔记。
访问[Rust 官网](https://rust-lang.org/zh-CN)或https://example.com/中文，公式$x_1中文$不动。

```rust
let msg = \"Rust中文123\";
```
"
        );
        // Formatting a second time is a no-op (idempotent).
        let spans2 = parse(&res.edit.replacement);
        assert!(format_spacing(&res.edit.replacement, &spans2, Selection::caret(0)).is_none());
    }

    #[test]
    fn format_spacing_selection_only() {
        let doc = "第1段Rust内容\n第2段Rust内容";
        let spans = parse(doc);
        let line1_end = doc.find('\n').unwrap();
        let res = format_spacing(
            doc,
            &spans,
            Selection {
                anchor: 0,
                head: line1_end,
            },
        )
        .unwrap();
        assert_eq!(res.edit.range, 0..line1_end);
        assert_eq!(res.edit.replacement, "第 1 段 Rust 内容");
        assert_eq!(res.edit.selection.anchor, 0);
        assert_eq!(res.edit.selection.head, res.edit.replacement.len());
    }

    #[test]
    fn inline_code_gets_spaces_around_cjk_on_typing_and_format() {
        // Typing opening backtick after CJK inserts leading space
        let doc = "使用";
        let adj = adjust_input(doc, &parse(doc), doc.len()..doc.len(), "`");
        assert_eq!(adj.text, " `");
        assert_eq!(adj.caret_offset, 2);

        // Typing CJK right after closed inline code inserts leading space
        let doc = "使用 `rust`";
        let adj = adjust_input(doc, &parse(doc), doc.len()..doc.len(), "语言");
        assert_eq!(adj.text, " 语言");
        assert_eq!(adj.caret_offset, adj.text.len());

        // Typing closing backtick right before CJK inserts trailing space
        let doc = "使用 `rust语言";
        let pos = "使用 `rust".len();
        let adj = adjust_input(doc, &parse(doc), pos..pos, "`");
        assert_eq!(adj.text, "` ");
        assert_eq!(adj.caret_offset, 1);

        // Formatting wraps inline code with spaces around CJK, leaving inner code untouched
        let doc = "使用`rust中文`语言，很好";
        let res = format_spacing(doc, &parse(doc), Selection::caret(0)).unwrap();
        assert_eq!(res.edit.replacement, "使用 `rust中文` 语言，很好");
    }
}
