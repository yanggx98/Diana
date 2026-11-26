//! Enter, Tab and Shift+Tab in lists and quotes: the edits behind them.

use crate::{
    FormatEdit, Selection,
    format::{PrefixEdit, apply_prefixes, selected_lines},
    markdown::{self, Span, SpanKind},
    motion,
};

/// The bullet or number of a list item.
enum Bullet {
    Char(char),
    Number { n: u64, delimiter: char },
}

/// A list marker at the start of a line: its indentation, bullet and total length in bytes
/// (the spaces after it included).
struct Marker {
    indent_len: usize,
    bullet: Bullet,
    len: usize,
}

fn parse_marker(line: &str) -> Option<Marker> {
    let indent_len = line.len() - line.trim_start_matches([' ', '\t']).len();
    let rest = &line[indent_len..];
    let first = rest.chars().next()?;
    let (bullet, bullet_len) = if matches!(first, '-' | '*' | '+') {
        (Bullet::Char(first), 1)
    } else if first.is_ascii_digit() {
        let digits = rest.chars().take_while(char::is_ascii_digit).count();
        let delimiter = rest[digits..]
            .chars()
            .next()
            .filter(|c| matches!(c, '.' | ')'))?;
        let n = rest[..digits].parse().ok()?;
        (Bullet::Number { n, delimiter }, digits + 1)
    } else {
        return None;
    };
    let after = &rest[bullet_len..];
    if !after.is_empty() && !after.starts_with([' ', '\t']) {
        return None; // `-text` and `1.5` are not list items
    }
    let spaces = after.len() - after.trim_start_matches([' ', '\t']).len();
    Some(Marker {
        indent_len,
        bullet,
        len: indent_len + bullet_len + spaces,
    })
}

fn covers(span: &Span, line: &std::ops::Range<usize>) -> bool {
    span.range.start <= line.start && line.end <= span.range.end
}

/// Width in columns of a line's leading whitespace (a tab is 4).
fn indent_width(indent: &str) -> usize {
    indent.chars().map(|c| if c == '\t' { 4 } else { 1 }).sum()
}

/// The edit Enter makes, or `None` when it should insert a plain newline.
///
/// In a list item it continues the list (next bullet or number, a fresh unchecked box after a
/// task); on an empty item it outdents a nested item or leaves the list. In a quote it
/// continues the quote, and on an empty quoted line leaves it. A non-empty selection is
/// replaced first.
pub fn enter_edit(text: &str, selection: Selection) -> Option<FormatEdit> {
    let range = selection.range();
    let line_range = motion::line_range(text, range.start);
    let line = &text[line_range.clone()];
    let spans = markdown::parse(text);
    if spans.iter().any(|s| {
        matches!(
            s.kind,
            SpanKind::CodeBlock
                | SpanKind::TableRow { .. }
                | SpanKind::TableDelimiter
                | SpanKind::FrontMatter
        ) && covers(s, &line_range)
    }) {
        return None;
    }

    // a quoted line
    if let Some(quote_marker) = spans
        .iter()
        .filter(|s| matches!(s.kind, SpanKind::BlockQuote { .. }) && covers(s, &line_range))
        .find_map(|s| {
            s.markers
                .iter()
                .find(|m| m.range.start >= line_range.start && m.range.end <= line_range.end)
        })
    {
        if range.start < quote_marker.range.end {
            return None;
        }
        let prefix = &text[quote_marker.range.clone()];
        if text[quote_marker.range.end..line_range.end]
            .trim()
            .is_empty()
        {
            return Some(FormatEdit {
                range: line_range.clone(),
                replacement: String::new(),
                selection: Selection::caret(line_range.start),
            });
        }
        let replacement = format!("\n{prefix}");
        return Some(FormatEdit {
            selection: Selection::caret(range.start + replacement.len()),
            range,
            replacement,
        });
    }

    // a list item line, judged by its marker: CommonMark does not count an empty nested item
    // as one while it is being typed, but Enter should still continue or leave the list
    let marker = parse_marker(line)?;
    if range.start < line_range.start + marker.len {
        return None;
    }
    let content = &line[marker.len..];
    let task = ["[ ]", "[x]", "[X]"].iter().any(|t| content.starts_with(t))
        && (content.len() == 3 || content[3..].starts_with([' ', '\t']));
    let rest = if task {
        content[3..].trim()
    } else {
        content.trim()
    };

    if rest.is_empty() {
        let indent = &line[..marker.indent_len];
        if indent_width(indent) > 0 {
            // a nested empty item moves out one level
            let unit = markdown::indent_unit(text);
            let n = if indent.starts_with('\t') {
                1
            } else {
                indent.chars().take_while(|&c| c == ' ').count().min(unit)
            };
            return Some(FormatEdit {
                range: line_range.start..line_range.start + n,
                replacement: String::new(),
                selection: Selection::caret(range.start - n),
            });
        }
        return Some(FormatEdit {
            range: line_range.clone(),
            replacement: String::new(),
            selection: Selection::caret(line_range.start),
        });
    }

    let bullet = match marker.bullet {
        Bullet::Char(c) => c.to_string(),
        Bullet::Number { n, delimiter } => format!("{}{delimiter}", n + 1),
    };
    let replacement = format!(
        "\n{}{bullet} {}",
        &line[..marker.indent_len],
        if task { "[ ] " } else { "" }
    );
    Some(FormatEdit {
        selection: Selection::caret(range.start + replacement.len()),
        range,
        replacement,
    })
}

/// The edit Tab (`outdent` false) or Shift+Tab makes on list lines: every selected line gains
/// or loses one indentation unit. `None` unless all the selected lines are list items.
pub fn indent_edit(text: &str, selection: Selection, outdent: bool) -> Option<FormatEdit> {
    let lines = selected_lines(text, &selection.range());
    if !lines
        .iter()
        .all(|l| parse_marker(&text[l.clone()]).is_some())
    {
        return None;
    }
    let spans = markdown::parse(text);
    if lines.iter().any(|l| {
        spans
            .iter()
            .any(|s| s.kind == SpanKind::CodeBlock && covers(s, l))
    }) {
        return None;
    }
    let unit = markdown::indent_unit(text);
    let edits: Vec<PrefixEdit> = lines
        .iter()
        .map(|l| {
            let line = &text[l.clone()];
            if outdent {
                let n = if line.starts_with('\t') {
                    1
                } else {
                    line.chars().take_while(|&c| c == ' ').count().min(unit)
                };
                PrefixEdit {
                    line_start: l.start,
                    old_len: n,
                    new: String::new(),
                }
            } else {
                PrefixEdit {
                    line_start: l.start,
                    old_len: 0,
                    new: " ".repeat(unit),
                }
            }
        })
        .collect();
    if outdent && edits.iter().all(|e| e.old_len == 0) {
        return None;
    }
    Some(apply_prefixes(text, &lines, &edits, selection))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Document;
    use std::time::Instant;

    /// Splits `src` at the `|` that marks the caret.
    fn caret(src: &str) -> (String, usize) {
        let at = src.find('‸').unwrap();
        (src.replacen('‸', "", 1), at)
    }

    /// The text after the edit with `|` at the new caret.
    fn after(text: &str, edit: &FormatEdit) -> String {
        let mut out = text.to_owned();
        out.replace_range(edit.range.clone(), &edit.replacement);
        out.insert(edit.selection.head, '‸');
        out
    }

    fn enter(src: &str) -> Option<String> {
        let (text, at) = caret(src);
        enter_edit(&text, Selection::caret(at)).map(|e| after(&text, &e))
    }

    fn indent(src: &str, outdent: bool) -> Option<String> {
        let (text, at) = caret(src);
        indent_edit(&text, Selection::caret(at), outdent).map(|e| after(&text, &e))
    }

    #[test]
    fn enter_continues_bullets_numbers_and_tasks() {
        assert_eq!(enter("- a‸").as_deref(), Some("- a\n- ‸"));
        assert_eq!(enter("* a‸").as_deref(), Some("* a\n* ‸"));
        assert_eq!(enter("1. a‸").as_deref(), Some("1. a\n2. ‸"));
        assert_eq!(enter("9. a‸").as_deref(), Some("9. a\n10. ‸"));
        assert_eq!(enter("- [x] a‸").as_deref(), Some("- [x] a\n- [ ] ‸"));
        assert_eq!(enter("  - a‸").as_deref(), Some("  - a\n  - ‸"));
    }

    #[test]
    fn enter_in_the_middle_of_an_item_splits_it() {
        assert_eq!(enter("- ab‸cd").as_deref(), Some("- ab\n- ‸cd"));
    }

    #[test]
    fn enter_on_an_empty_item_exits_the_list() {
        assert_eq!(enter("- a\n- ‸").as_deref(), Some("- a\n‸"));
        assert_eq!(enter("- a\n  - ‸").as_deref(), Some("- a\n- ‸"));
        assert_eq!(enter("- [ ] ‸").as_deref(), Some("‸"));
        assert_eq!(enter("1. ‸").as_deref(), Some("‸"));
    }

    #[test]
    fn enter_continues_quotes() {
        assert_eq!(enter("> a‸").as_deref(), Some("> a\n> ‸"));
        assert_eq!(enter("> a\n> ‸").as_deref(), Some("> a\n‸"));
        assert_eq!(enter("> > a‸").as_deref(), Some("> > a\n> > ‸"));
    }

    #[test]
    fn enter_elsewhere_is_a_plain_newline() {
        assert_eq!(enter("para‸"), None);
        assert_eq!(enter("| a |\n|---|\n| 1 |‸"), None);
        assert_eq!(enter("```\n- x‸\n```"), None);
        assert_eq!(enter("-text‸"), None);
        assert_eq!(enter("‸- a"), None, "before the marker");
    }

    #[test]
    fn enter_with_a_selection_replaces_it_first() {
        let edit = enter_edit("- abc", Selection { anchor: 3, head: 4 }).unwrap();
        assert_eq!(after("- abc", &edit), "- a\n- ‸c");
    }

    #[test]
    fn tab_indents_list_lines_only() {
        assert_eq!(indent("- a‸", false).as_deref(), Some("  - a‸"));
        // the file already indents by four, so Tab does too
        assert_eq!(
            indent("- a‸\n    - b", false).as_deref(),
            Some("    - a‸\n    - b")
        );
        assert_eq!(indent("x‸", false), None);
        assert_eq!(indent("1. a‸", false).as_deref(), Some("  1. a‸"));
    }

    #[test]
    fn selection_over_several_list_lines() {
        let text = "- a\n- b\n- c";
        let sel = Selection {
            anchor: 0,
            head: text.len(),
        };
        let edit = indent_edit(text, sel, false).unwrap();
        let mut out = text.to_owned();
        out.replace_range(edit.range.clone(), &edit.replacement);
        assert_eq!(out, "  - a\n  - b\n  - c");
        assert_eq!(&out[edit.selection.range()], "- a\n  - b\n  - c");
        // a selection that mixes list and other lines is left alone
        let mixed = "- a\nx\n- c";
        let sel = Selection {
            anchor: 0,
            head: mixed.len(),
        };
        assert_eq!(indent_edit(mixed, sel, false), None);
    }

    #[test]
    fn shift_tab_outdents_and_stops_at_zero() {
        assert_eq!(
            indent("- x\n  - y\n    - a‸", true).as_deref(),
            Some("- x\n  - y\n  - a‸")
        );
        assert_eq!(indent("- a‸", true), None);
        assert_eq!(indent("x‸", true), None);
        assert_eq!(indent("\t- a‸", true).as_deref(), Some("- a‸"));
    }

    #[test]
    fn document_edits_are_one_undo_step_and_multibyte_safe() {
        let now = Instant::now();
        let mut d = Document::from_bytes("- 你好".as_bytes()).unwrap();
        d.set_selection(Selection::caret(d.text().len()));
        d.enter(now);
        assert_eq!(d.text(), "- 你好\n- ");
        assert_eq!(d.selection(), Selection::caret(d.text().len()));
        assert!(d.undo());
        assert_eq!(d.text(), "- 你好");
        // Tab and Shift+Tab through the document
        d.set_selection(Selection::caret(0));
        assert!(d.indent(false, now));
        assert_eq!(d.text(), "  - 你好");
        assert!(d.indent(true, now));
        assert_eq!(d.text(), "- 你好");
        assert!(!d.indent(true, now));
        // a plain line gets a plain newline
        let mut p = Document::from_bytes(b"para").unwrap();
        p.set_selection(Selection::caret(4));
        p.enter(now);
        assert_eq!(p.text(), "para\n");
    }
}
