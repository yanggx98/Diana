//! Smart typing micro-interactions: selection wrapping, URL paste-to-link, Tab-out over closing
//! delimiters, CJK punctuation triggers, and context-aware multi-line paste.
//!
//! Pure text logic with no UI dependencies.

use std::ops::Range;

use crate::{
    FormatEdit, Selection,
    markdown::{Span, SpanKind},
    motion,
};

/// Returns whether `offset` lies inside a code block, inline code span, or front matter where
/// Markdown auto-transforms should not fire.
fn in_literal_span(spans: &[Span], offset: usize) -> bool {
    spans.iter().any(|s| {
        matches!(
            s.kind,
            SpanKind::CodeBlock | SpanKind::Code | SpanKind::FrontMatter
        ) && s.range.start <= offset
            && offset <= s.range.end
    })
}

/// Returns whether `offset` lies strictly inside a code block or front matter.
fn in_code_block_or_front_matter(spans: &[Span], offset: usize) -> bool {
    spans.iter().any(|s| {
        matches!(s.kind, SpanKind::CodeBlock | SpanKind::FrontMatter)
            && s.range.start <= offset
            && offset <= s.range.end
    })
}

/// Matching `(open, close)` pair for single-character selection wrapping.
fn wrap_pair(typed: &str) -> Option<(&'static str, &'static str)> {
    match typed {
        "*" => Some(("*", "*")),
        "_" => Some(("_", "_")),
        "~" => Some(("~", "~")),
        "`" => Some(("`", "`")),
        "=" => Some(("=", "=")),
        "$" => Some(("$", "$")),
        "(" => Some(("(", ")")),
        "[" => Some(("[", "]")),
        "{" => Some(("{", "}")),
        "\"" => Some(("\"", "\"")),
        "'" => Some(("'", "'")),
        "（" => Some(("（", "）")),
        "【" => Some(("【", "】")),
        "「" => Some(("「", "」")),
        "『" => Some(("『", "』")),
        "《" => Some(("《", "》")),
        "“" => Some(("“", "”")),
        _ => None,
    }
}

/// The same source ranges drive the preview and the eventual undoable edit.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct DeletePair {
    pub open: Range<usize>,
    pub close: Range<usize>,
}

impl DeletePair {
    pub fn edit(&self, text: &str, caret: usize) -> FormatEdit {
        let replacement = text[self.open.end..self.close.start].to_owned();
        let pos = if caret <= self.open.end {
            self.open.start
        } else {
            self.open.start + replacement.len()
        };
        FormatEdit {
            range: self.open.start..self.close.end,
            replacement,
            selection: Selection::caret(pos),
        }
    }
}

/// Only unwrap recognized Markdown. Literal punctuation must be empty.
pub fn delete_pair(text: &str, spans: &[Span], caret: usize, backward: bool) -> Option<DeletePair> {
    let before = text.get(..caret)?;
    let after = &text[caret..];
    let adjacent = if backward {
        before.chars().next_back()?
    } else {
        after.chars().next()?
    };
    if !adjacent.is_ascii_punctuation() && !"（）【】「」『』《》“”‘’".contains(adjacent)
    {
        return None;
    }
    if in_code_block_or_front_matter(spans, caret)
        || spans.iter().any(|s| {
            s.range.start <= caret
                && caret <= s.range.end
                && match s.kind {
                    SpanKind::Image | SpanKind::Task { .. } | SpanKind::TableDelimiter => true,
                    SpanKind::Link => s.markers.iter().any(|m| m.range.contains(&caret)),
                    _ => false,
                }
        })
    {
        return None;
    }

    for span in spans
        .iter()
        .filter(|s| s.range.start <= caret && caret <= s.range.end)
    {
        if !matches!(
            span.kind,
            SpanKind::Strong
                | SpanKind::Emphasis
                | SpanKind::Strikethrough
                | SpanKind::Highlight
                | SpanKind::Code
        ) {
            continue;
        }
        let [left, right] = span.markers.as_slice() else {
            continue;
        };
        let (a, b) = (&left.range, &right.range);
        if !(if backward {
            caret == a.end || caret == b.end
        } else {
            caret == a.start || caret == b.start
        }) {
            continue;
        }
        // CommonMark nests strong inside emphasis for triple stars. Peel one star
        // at the inner edge first, leaving the bold pair intact.
        let triple = span.kind == SpanKind::Strong
            && a.len() == 2
            && b.len() == 2
            && spans.iter().any(|s| {
                s.kind == SpanKind::Emphasis
                    && s.range.start + 1 == a.start
                    && s.range.end == b.end + 1
            })
            && text.as_bytes()[a.start - 1] == text.as_bytes()[a.start]
            && text.as_bytes()[b.end] == text.as_bytes()[b.start];
        if triple && (caret == a.end || caret == b.start) {
            return Some(DeletePair {
                open: a.end - 1..a.end,
                close: b.start..b.start + 1,
            });
        }
        return Some(DeletePair {
            open: a.clone(),
            close: b.clone(),
        });
    }

    // Empty delimiters have no inline span. Don't mistake the middle of a
    // non-empty marker, an escaped opener or a code literal for an empty pair.
    if in_literal_span(spans, caret)
        || spans.iter().any(|s| {
            s.markers
                .iter()
                .any(|m| m.range.start < caret && caret < m.range.end)
        })
    {
        return None;
    }
    let left = before.chars().next_back()?;
    let (open, close) = match left {
        '‘' => ("‘", "’"),
        '*' | '_' | '~' | '=' | '`' => {
            let count = before.chars().rev().take_while(|&c| c == left).count();
            if count != after.chars().take_while(|&c| c == left).count() {
                return None;
            }
            let n = match (left, count) {
                ('*' | '_', 1 | 2) | ('~' | '=', 2) | ('`', 1) => count,
                ('*' | '_', 3) => 1,
                _ => return None,
            };
            let mark = &before[caret - n..];
            (mark, mark)
        }
        _ => wrap_pair(&before[caret - left.len_utf8()..])?,
    };
    let start = caret - open.len();
    if open == "$"
        || !after.starts_with(close)
        || text[..start]
            .bytes()
            .rev()
            .take_while(|&c| c == b'\\')
            .count()
            % 2
            == 1
    {
        return None;
    }
    Some(DeletePair {
        open: start..caret,
        close: caret..caret + close.len(),
    })
}

/// When the user has a single-line selection and types a pairing delimiter (like `*`, `` ` ``,
/// `=`, `(`, `[`, `「`), wraps the selected text instead of overwriting it.
///
/// The resulting selection stays around the inner text so typing `*` twice produces `**text**`,
/// typing `=` twice produces `==text==`, and so on.
pub fn wrap_selection(text: &str, range: Range<usize>, typed: &str) -> Option<FormatEdit> {
    if range.is_empty() {
        return None;
    }
    let (open, close) = wrap_pair(typed)?;
    let selected = text.get(range.clone())?;
    if selected.contains('\n') {
        return None;
    }
    let mut replacement = String::with_capacity(open.len() + selected.len() + close.len());
    replacement.push_str(open);
    replacement.push_str(selected);
    replacement.push_str(close);
    let inner_start = range.start + open.len();
    let inner_end = inner_start + selected.len();
    Some(FormatEdit {
        range,
        replacement,
        selection: Selection {
            anchor: inner_start,
            head: inner_end,
        },
    })
}

/// Returns whether `s` is a standalone HTTP(S) URL suitable for turning a selection into a
/// Markdown link on paste.
pub fn is_http_url(s: &str) -> bool {
    let trimmed = s.trim();
    let rest = trimmed
        .strip_prefix("https://")
        .or_else(|| trimmed.strip_prefix("http://"));
    let Some(rest) = rest else {
        return false;
    };
    !rest.is_empty()
        && !trimmed.chars().any(char::is_whitespace)
        && rest.chars().next().is_some_and(|c| c != '/')
}

/// Normalizes CRLF and lone CR line endings to LF.
fn normalize_lf(s: &str) -> String {
    s.replace("\r\n", "\n").replace('\r', "\n")
}

/// Leading blockquote prefix on a line (e.g. `"> "`, `"> > "`, `"  > "`).
fn quote_prefix(line: &str) -> Option<&str> {
    let bytes = line.as_bytes();
    let mut i = 0;
    let mut saw_gt = false;
    while i < bytes.len() {
        let ws_start = i;
        while i < bytes.len() && (bytes[i] == b' ' || bytes[i] == b'\t') {
            i += 1;
        }
        if i < bytes.len() && bytes[i] == b'>' {
            saw_gt = true;
            i += 1;
            if i < bytes.len() && bytes[i] == b' ' {
                i += 1;
            }
        } else {
            i = ws_start;
            break;
        }
    }
    saw_gt.then(|| &line[..i])
}

/// Continuation indentation for a list item line (unordered, task, or ordered), returning the
/// spaces to prepend to subsequent pasted lines so they remain inside the list item.
fn list_continuation_indent(line: &str) -> Option<String> {
    let indent_len = line
        .bytes()
        .take_while(|&b| b == b' ' || b == b'\t')
        .count();
    let rest = &line[indent_len..];
    let marker_len = if rest.starts_with("- ") || rest.starts_with("* ") || rest.starts_with("+ ") {
        2
    } else {
        let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
        if digits > 0
            && let Some(after_digits) = rest.get(digits..)
            && (after_digits.starts_with(". ") || after_digits.starts_with(") "))
        {
            digits + 2
        } else {
            return None;
        }
    };
    let mut out = String::with_capacity(indent_len + marker_len);
    out.push_str(&line[..indent_len]);
    for _ in 0..marker_len {
        out.push(' ');
    }
    Some(out)
}

/// Whether `line` already looks like a Markdown list item (possibly indented).
fn looks_like_list_item(line: &str) -> bool {
    let trimmed = line.trim_start_matches([' ', '\t']);
    if trimmed.starts_with("- ") || trimmed.starts_with("* ") || trimmed.starts_with("+ ") {
        return true;
    }
    let digits = trimmed.bytes().take_while(u8::is_ascii_digit).count();
    digits > 0
        && trimmed
            .get(digits..)
            .is_some_and(|r| r.starts_with(". ") || r.starts_with(") "))
}

/// Transforms pasted text based on selection and surrounding block context:
///
/// 1. Pasting an HTTP(S) URL onto a single-line non-URL selection creates `[selection](url)`.
/// 2. Pasting multi-line text inside a blockquote or list item inherits the quote prefix or list
///    continuation indentation on subsequent lines.
///
/// Returns `None` when the paste should proceed verbatim.
pub fn smart_paste(
    text: &str,
    spans: &[Span],
    range: Range<usize>,
    pasted: &str,
) -> Option<FormatEdit> {
    if pasted.is_empty() {
        return None;
    }

    // 1. Paste URL over non-empty single-line selection -> [selection](url)
    if !range.is_empty()
        && !in_literal_span(spans, range.start)
        && is_http_url(pasted)
        && let Some(selected) = text.get(range.clone())
        && !selected.contains('\n')
        && !is_http_url(selected)
    {
        let url = pasted.trim();
        let replacement = format!("[{selected}]({url})");
        let end = range.start + replacement.len();
        return Some(FormatEdit {
            range,
            replacement,
            selection: Selection::caret(end),
        });
    }

    // 2. Multi-line paste inside blockquote or list item inherits prefix/indent.
    if !pasted.contains(['\n', '\r']) || in_code_block_or_front_matter(spans, range.start) {
        return None;
    }

    let line_range = motion::line_range(text, range.start);
    let line_before = text.get(line_range.start..range.start)?;

    if let Some(prefix) = quote_prefix(line_before) {
        let normalized = normalize_lf(pasted);
        let mut lines = normalized.split('\n');
        let first = lines.next().unwrap_or("");
        let empty_prefix = prefix.trim_end();
        let mut out = String::with_capacity(normalized.len() + prefix.len() * 4);
        out.push_str(first);
        let mut changed = false;
        for line in lines {
            out.push('\n');
            if line.is_empty() {
                out.push_str(empty_prefix);
                changed = true;
            } else if line.starts_with(prefix) || line.trim_start().starts_with('>') {
                out.push_str(line);
            } else {
                out.push_str(prefix);
                out.push_str(line);
                changed = true;
            }
        }
        if changed {
            let end = range.start + out.len();
            return Some(FormatEdit {
                range,
                replacement: out,
                selection: Selection::caret(end),
            });
        }
        return None;
    }

    if let Some(indent) = list_continuation_indent(line_before) {
        let normalized = normalize_lf(pasted);
        let mut lines = normalized.split('\n');
        let first = lines.next().unwrap_or("");
        let rest: Vec<&str> = lines.collect();
        // If the pasted snippet already consists of list items, preserve them as-is.
        if rest.iter().any(|l| looks_like_list_item(l)) {
            return None;
        }
        let mut out = String::with_capacity(normalized.len() + indent.len() * rest.len());
        out.push_str(first);
        let mut changed = false;
        for line in rest {
            out.push('\n');
            if !line.is_empty() && !line.starts_with(&indent) {
                out.push_str(&indent);
                changed = true;
            }
            out.push_str(line);
        }
        if changed {
            let end = range.start + out.len();
            return Some(FormatEdit {
                range,
                replacement: out,
                selection: Selection::caret(end),
            });
        }
    }

    None
}

/// Closing delimiters that `Tab` can jump over when the caret sits right before them, ordered
/// longest-first so multi-character Markdown markers are stepped over in one press.
const TAB_OUT_PAIRS: &[(&str, &str)] = &[
    ("***", "***"),
    ("~~~", "~~~"),
    ("**", "**"),
    ("__", "__"),
    ("~~", "~~"),
    ("==", "=="),
    ("$$", "$$"),
    ("`", "`"),
    ("*", "*"),
    ("_", "_"),
    ("$", "$"),
    ("(", ")"),
    ("[", "]"),
    ("{", "}"),
    ("\"", "\""),
    ("'", "'"),
    ("（", "）"),
    ("【", "】"),
    ("「", "」"),
    ("『", "』"),
    ("《", "》"),
    ("“", "”"),
    ("‘", "’"),
];

/// Returns the byte offset right after a closing inline delimiter immediately following the caret,
/// if `Tab` should jump out of it instead of inserting spaces.
pub fn tab_out_target(text: &str, spans: &[Span], caret: usize) -> Option<usize> {
    if in_code_block_or_front_matter(spans, caret) {
        return None;
    }
    let line = motion::line_range(text, caret);
    let before = text.get(line.start..caret)?;
    let after = text.get(caret..line.end)?;
    if after.is_empty() || before.trim().is_empty() {
        return None;
    }
    for &(open, close) in TAB_OUT_PAIRS {
        if after.starts_with(close) && before.contains(open) {
            return Some(caret + close.len());
        }
    }
    None
}

/// CJK punctuation shortcuts that avoid switching input methods while writing Markdown:
///
/// - Three middle dots `···` at line start (after optional indent/quote prefix) -> fenced code
///   block `` ```\n\n``` `` (or `` ``` `` if text follows on the same line).
/// - Two full-width equals `＝＝` -> `==` (highlight).
/// - Full-width `》` + space at line start -> `> ` (blockquote).
pub fn cjk_trigger(
    text: &str,
    spans: &[Span],
    range: Range<usize>,
    typed: &str,
) -> Option<FormatEdit> {
    if !range.is_empty() || in_literal_span(spans, range.start) {
        return None;
    }
    let line = motion::line_range(text, range.start);
    let before = text.get(line.start..range.start)?;
    let after = text.get(range.start..line.end)?;

    // 1. `···` at start of line (or after indent/quote prefix) -> fenced code block
    if typed == "·" && before.ends_with("··") {
        let prefix_end = before.len() - "··".len();
        let leading = &before[..prefix_end];
        let is_line_start_prefix = leading.bytes().all(|b| b == b' ' || b == b'\t')
            || quote_prefix(leading).is_some_and(|p| p.len() == leading.len());
        if is_line_start_prefix {
            let replace_start = line.start + prefix_end;
            if after.trim().is_empty() {
                let indent = leading;
                let replacement = format!("```\n{indent}\n{indent}```");
                let caret = replace_start + 3; // right after ``` so user can type language
                return Some(FormatEdit {
                    range: replace_start..range.end,
                    replacement,
                    selection: Selection::caret(caret),
                });
            }
            let caret = replace_start + 3;
            return Some(FormatEdit {
                range: replace_start..range.end,
                replacement: "```".to_owned(),
                selection: Selection::caret(caret),
            });
        }
    }

    // 2. `＝＝` -> `==`
    if typed == "＝" && before.ends_with('＝') {
        let replace_start = range.start - '＝'.len_utf8();
        return Some(FormatEdit {
            range: replace_start..range.end,
            replacement: "==".to_owned(),
            selection: Selection::caret(replace_start + 2),
        });
    }

    // 3. `》 ` at line start -> `> `
    if typed == " " && before.ends_with('》') {
        let prefix_end = before.len() - '》'.len_utf8();
        let leading = &before[..prefix_end];
        if leading.bytes().all(|b| b == b' ' || b == b'\t') {
            let replace_start = line.start + prefix_end;
            return Some(FormatEdit {
                range: replace_start..range.end,
                replacement: "> ".to_owned(),
                selection: Selection::caret(replace_start + 2),
            });
        }
    }

    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::markdown;

    #[test]
    fn delete_pairs_at_format_edges() {
        for (src, expected) in [
            ("**|你好**", "|你好"),
            ("**你好|**", "你好|"),
            ("|**你好**", "|你好"),
            ("**你好**|", "你好|"),
            ("***|你好***", "**|你好**"),
            ("==|你好==", "|你好"),
            ("~~|你好~~", "|你好"),
            ("_|你好_", "|你好"),
            ("`|Rust`", "|Rust"),
            ("（|）", "|"),
            ("“|”", "|"),
            ("a(|)", "a|"),
            ("**|**", "|"),
            ("==|==", "|"),
            ("空~~|~~", "空|"),
            ("`|`", "|"),
            ("【|】", "|"),
        ] {
            let p = src.find('|').unwrap();
            let text = src.replace('|', "");
            let spans = markdown::parse(&text);
            let back = !src.starts_with('|') && src != "**你好|**";
            let edit = delete_pair(&text, &spans, p, back)
                .unwrap_or_else(|| panic!("{src}: {spans:?}"))
                .edit(&text, p);
            let mut result = text;
            result.replace_range(edit.range, &edit.replacement);
            result.insert(edit.selection.head, '|');
            assert_eq!(result, expected, "{src}");
        }
    }

    #[test]
    fn normal_delete_inside_content_and_protected_regions() {
        for src in [
            "**文本|**",
            "（|文本）",
            "*|*bold**",
            "\\(|)",
            "`(|)`",
            "[x](|)",
            "```rust\n(|)\n```",
            "---\nx: (|)\n---\n",
        ] {
            let p = src.find('|').unwrap();
            let text = src.replace('|', "");
            assert!(
                delete_pair(&text, &markdown::parse(&text), p, true).is_none(),
                "{src}"
            );
        }
    }

    #[test]
    fn wrap_selection_keeps_inner_selected_for_double_tap() {
        let text = "hello world";
        let edit = wrap_selection(text, 6..11, "*").expect("wraps");
        assert_eq!(edit.replacement, "*world*");
        assert_eq!(
            edit.selection,
            Selection {
                anchor: 7,
                head: 12
            }
        );

        // Typing `*` a second time wraps `*world*` -> `**world**` if inner stayed selected:
        let next = "hello *world*";
        let edit2 = wrap_selection(next, 7..12, "*").expect("wraps again");
        assert_eq!(edit2.replacement, "*world*");
        assert_eq!(
            edit2.selection,
            Selection {
                anchor: 8,
                head: 13
            }
        );
    }

    #[test]
    fn wrap_selection_supports_cjk_brackets_and_skips_multiline() {
        let edit = wrap_selection("你好世界", 0..6, "「").expect("wraps");
        assert_eq!(edit.replacement, "「你好」");
        assert_eq!(
            edit.selection,
            Selection {
                anchor: "「".len(),
                head: "「你好".len()
            }
        );
        assert!(wrap_selection("a\nb", 0..3, "*").is_none());
    }

    #[test]
    fn smart_paste_url_over_selection_makes_markdown_link() {
        let text = "check Diana out";
        let spans = markdown::parse(text);
        let edit = smart_paste(text, &spans, 6..11, "https://example.com/diana").expect("link");
        assert_eq!(edit.replacement, "[Diana](https://example.com/diana)");
        assert_eq!(edit.selection, Selection::caret(6 + edit.replacement.len()));
    }

    #[test]
    fn smart_paste_url_over_url_does_not_nest() {
        let text = "https://old.example.com";
        let spans = markdown::parse(text);
        assert!(smart_paste(text, &spans, 0..text.len(), "https://new.example.com").is_none());
    }

    #[test]
    fn smart_paste_multiline_inherits_blockquote() {
        let text = "> first";
        let spans = markdown::parse(text);
        let edit = smart_paste(
            text,
            &spans,
            text.len()..text.len(),
            " line\nsecond\n\nthird",
        )
        .expect("quote paste");
        assert_eq!(edit.replacement, " line\n> second\n>\n> third");
    }

    #[test]
    fn smart_paste_multiline_inherits_list_indent() {
        let text = "  - item";
        let spans = markdown::parse(text);
        let edit = smart_paste(
            text,
            &spans,
            text.len()..text.len(),
            " one\nline two\nline three",
        )
        .expect("list paste");
        assert_eq!(edit.replacement, " one\n    line two\n    line three");
    }

    #[test]
    fn tab_out_jumps_over_closing_delimiters() {
        let text = "say **bold** here";
        let spans = markdown::parse(text);
        assert_eq!(tab_out_target(text, &spans, 10), Some(12));

        let cjk = "看「这里」吧";
        let spans = markdown::parse(cjk);
        let before_close = "看「这里".len();
        assert_eq!(
            tab_out_target(cjk, &spans, before_close),
            Some(before_close + "」".len())
        );

        let code = "```\nfoo)\n```";
        let spans = markdown::parse(code);
        assert_eq!(tab_out_target(code, &spans, 7), None);
    }

    #[test]
    fn cjk_trigger_triple_middle_dot_makes_code_fence() {
        let text = "··";
        let spans = markdown::parse(text);
        let edit = cjk_trigger(text, &spans, text.len()..text.len(), "·").expect("fence");
        assert_eq!(edit.range, 0..text.len());
        assert_eq!(edit.replacement, "```\n\n```");
        assert_eq!(edit.selection, Selection::caret(3));
    }

    #[test]
    fn cjk_trigger_equals_and_quote() {
        let text = "hello ＝";
        let spans = markdown::parse(text);
        let edit = cjk_trigger(text, &spans, text.len()..text.len(), "＝").expect("highlight");
        assert_eq!(edit.replacement, "==");
        assert_eq!(edit.range, 6..text.len());

        let q = "》";
        let spans = markdown::parse(q);
        let edit = cjk_trigger(q, &spans, q.len()..q.len(), " ").expect("quote");
        assert_eq!(edit.range, 0..q.len());
        assert_eq!(edit.replacement, "> ");
    }
}
