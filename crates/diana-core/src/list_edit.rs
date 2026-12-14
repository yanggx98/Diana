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
    bullet_len: usize,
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
        bullet_len,
        bullet,
        len: indent_len + bullet_len + spaces,
    })
}

/// Finds the number of the nearest preceding ordered list item at `target_indent` columns
/// before `before_line_start` (within the same `quote_depth`), skipping deeper nested items
/// and continuation lines.
fn prev_ordered_number(
    text: &str,
    before_line_start: usize,
    target_indent: usize,
    delimiter: char,
    quote_depth: usize,
) -> Option<u64> {
    let mut pos = before_line_start;
    while pos > 0 {
        let prev_end = pos - 1; // byte before '\n'
        let prev_start = text[..prev_end].rfind('\n').map_or(0, |i| i + 1);
        let raw_line = &text[prev_start..prev_end];
        let (q_len, q_d) = markdown::quote_prefix(raw_line);
        if q_d != quote_depth {
            return None;
        }
        let line = &raw_line[q_len..];
        if line.trim().is_empty() {
            return None;
        }
        if let Some(m) = parse_marker(line) {
            let w = indent_width(&line[..m.indent_len]);
            if w > target_indent {
                pos = prev_start;
                continue;
            }
            if w < target_indent {
                return None;
            }
            return match m.bullet {
                Bullet::Number { n, delimiter: d } if d == delimiter => Some(n),
                _ => None,
            };
        }
        let ws = line.len() - line.trim_start_matches([' ', '\t']).len();
        if indent_width(&line[..ws]) > target_indent {
            pos = prev_start;
            continue;
        }
        return None;
    }
    None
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
    enter_edit_with_spans(text, selection, &markdown::parse(text))
}

pub(crate) fn enter_edit_with_spans(
    text: &str,
    selection: Selection,
    spans: &[Span],
) -> Option<FormatEdit> {
    let range = selection.range();
    let line_range = motion::line_range(text, range.start);
    let line = &text[line_range.clone()];

    if let Some(code_span) = spans
        .iter()
        .find(|s| s.kind == SpanKind::CodeBlock && covers(s, &line_range))
    {
        // Inside an indented fenced code block (e.g. nested under a list item), pressing Enter
        // before the closing fence preserves the block's list-level indentation so the new line
        // does not break out of the list item and terminate the code block.
        let closing_start = (code_span.markers.len() >= 2)
            .then(|| code_span.markers.last())
            .flatten()
            .filter(|m| m.range.end == code_span.range.end)
            .map(|m| m.range.start);
        let on_closing_fence = closing_start.is_some_and(|cs| line_range.start >= cs);
        if !on_closing_fence {
            let open_line = motion::line_range(text, code_span.range.start);
            let open_src = &text[open_line];
            let fence_pos = open_src
                .find("```")
                .or_else(|| open_src.find("~~~"))
                .unwrap_or(0);
            if fence_pos > 0 {
                let prefix: String = open_src[..fence_pos]
                    .chars()
                    .map(|c| if matches!(c, '\t' | '>') { c } else { ' ' })
                    .collect();
                let replacement = format!("\n{prefix}");
                return Some(FormatEdit {
                    selection: Selection::caret(range.start + replacement.len()),
                    range,
                    replacement,
                });
            }
        }
        return None;
    }
    if spans.iter().any(|s| {
        matches!(
            s.kind,
            SpanKind::TableRow { .. } | SpanKind::TableDelimiter | SpanKind::FrontMatter
        ) && covers(s, &line_range)
    }) {
        return None;
    }

    // a quoted line (including inside a callout)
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
        let after_quote = &text[quote_marker.range.end..line_range.end];
        let q_depth = prefix.matches('>').count();
        if let Some(marker) = parse_marker(after_quote)
            && range.start >= quote_marker.range.end + marker.len
        {
            let content = &after_quote[marker.len..];
            let task = ["[ ]", "[x]", "[X]"].iter().any(|t| content.starts_with(t))
                && (content.len() == 3 || content[3..].starts_with([' ', '\t']));
            let rest = if task {
                content[3..].trim()
            } else {
                content.trim()
            };
            if rest.is_empty() {
                let indent = &after_quote[..marker.indent_len];
                if indent_width(indent) > 0 {
                    let unit = markdown::indent_unit(text);
                    let n = if indent.starts_with('\t') {
                        1
                    } else {
                        indent.chars().take_while(|&c| c == ' ').count().min(unit)
                    };
                    if let Bullet::Number { delimiter, .. } = marker.bullet {
                        let new_indent = &indent[n..];
                        let new_num = prev_ordered_number(
                            text,
                            line_range.start,
                            indent_width(new_indent),
                            delimiter,
                            q_depth,
                        )
                        .map_or(1, |prev| prev + 1);
                        let old_prefix_len = marker.indent_len + marker.bullet_len;
                        let new_prefix = format!("{new_indent}{new_num}{delimiter}");
                        let new_head = range.start + new_prefix.len() - old_prefix_len;
                        return Some(FormatEdit {
                            range: quote_marker.range.end..quote_marker.range.end + old_prefix_len,
                            replacement: new_prefix,
                            selection: Selection::caret(new_head),
                        });
                    }
                    return Some(FormatEdit {
                        range: quote_marker.range.end..quote_marker.range.end + n,
                        replacement: String::new(),
                        selection: Selection::caret(range.start - n),
                    });
                }
                // Top-level empty list item inside a quote/callout: exit the list but stay in
                // the quote/callout.
                return Some(FormatEdit {
                    range: quote_marker.range.end..line_range.end,
                    replacement: String::new(),
                    selection: Selection::caret(quote_marker.range.end),
                });
            }
            let bullet = match marker.bullet {
                Bullet::Char(c) => c.to_string(),
                Bullet::Number { n, delimiter } => format!("{}{delimiter}", n + 1),
            };
            let replacement = format!(
                "\n{prefix}{}{bullet} {}",
                &after_quote[..marker.indent_len],
                if task { "[ ] " } else { "" }
            );
            return Some(FormatEdit {
                selection: Selection::caret(range.start + replacement.len()),
                range,
                replacement,
            });
        }
        if after_quote.trim().is_empty() {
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
            if let Bullet::Number { delimiter, .. } = marker.bullet {
                let new_indent = &indent[n..];
                let new_num = prev_ordered_number(
                    text,
                    line_range.start,
                    indent_width(new_indent),
                    delimiter,
                    0,
                )
                .map_or(1, |prev| prev + 1);
                let old_prefix_len = marker.indent_len + marker.bullet_len;
                let new_prefix = format!("{new_indent}{new_num}{delimiter}");
                let new_head = range.start + new_prefix.len() - old_prefix_len;
                return Some(FormatEdit {
                    range: line_range.start..line_range.start + old_prefix_len,
                    replacement: new_prefix,
                    selection: Selection::caret(new_head),
                });
            }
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

/// The edit Backspace makes in Live mode on:
/// 1. the visual start of a line inside an indented fenced code block (deletes the hidden
///    list-prefix indentation together with the preceding newline in one press), or
/// 2. right after a list marker / task box (`- `, `1. `, `- [ ] `, indented or top-level):
///    deletes the entire empty list row (including its preceding newline when not on the first
///    line), or removes the list marker while keeping any trailing text on the line.
///
/// Returns `None` when Backspace should perform a normal single-grapheme deletion.
pub fn backspace_edit(text: &str, selection: Selection) -> Option<FormatEdit> {
    if !selection.is_empty() {
        return None;
    }
    let caret = selection.head;
    let line_range = motion::line_range(text, caret);
    let spans = markdown::parse(text);

    // 1. Inside an indented fenced code block: delete `\n` + hidden list-prefix whitespace at once.
    if let Some(code_span) = spans
        .iter()
        .find(|s| s.kind == SpanKind::CodeBlock && covers(s, &line_range))
    {
        if line_range.start > code_span.range.start && line_range.start > 0 {
            let open_line = motion::line_range(text, code_span.range.start);
            let open_src = &text[open_line];
            let fence_pos = open_src
                .find("```")
                .or_else(|| open_src.find("~~~"))
                .unwrap_or(0);
            let (open_q, open_qd) = markdown::quote_prefix(&open_src[..fence_pos]);
            let prefix_cols = indent_width(&open_src[open_q..fence_pos]);
            let before = &text[line_range.start..caret];
            let before_q = markdown::quote_prefix_up_to(before, open_qd);
            let before_ws = &before[before_q..];
            if (open_qd > 0 || prefix_cols > 0)
                && !before.is_empty()
                && before_ws.bytes().all(|b| matches!(b, b' ' | b'\t'))
                && indent_width(before_ws) <= prefix_cols
            {
                let start = line_range.start - 1;
                return Some(FormatEdit {
                    range: start..caret,
                    replacement: String::new(),
                    selection: Selection::caret(start),
                });
            }
        }
        return None;
    }

    if spans.iter().any(|s| {
        matches!(
            s.kind,
            SpanKind::TableRow { .. } | SpanKind::TableDelimiter | SpanKind::FrontMatter
        ) && covers(s, &line_range)
    }) {
        return None;
    }

    // 2. Right after a list marker (or task box), either top-level or inside a quote/callout.
    let raw_line = &text[line_range.clone()];
    let (q_len, q_depth) = markdown::quote_prefix(raw_line);
    let line = &raw_line[q_len..];
    let marker = parse_marker(line)?;
    let content = &line[marker.len..];
    let mut marker_end = marker.len;
    if ["[ ]", "[x]", "[X]"].iter().any(|t| content.starts_with(t))
        && (content.len() == 3 || content[3..].starts_with([' ', '\t']))
    {
        let after_box = &content[3..];
        let ws = after_box.len() - after_box.trim_start_matches([' ', '\t']).len();
        marker_end += 3 + ws;
    }
    let content_start = line_range.start + q_len;
    if caret != content_start + marker_end {
        return None;
    }
    if q_depth > 0 {
        // Inside a quote/callout, remove the list marker while keeping the quote prefix.
        return Some(FormatEdit {
            range: content_start..caret,
            replacement: String::new(),
            selection: Selection::caret(content_start),
        });
    }
    if line[marker_end..].trim().is_empty() {
        let remove_start = if line_range.start > 0 {
            line_range.start - 1
        } else {
            0
        };
        return Some(FormatEdit {
            range: remove_start..line_range.end,
            replacement: String::new(),
            selection: Selection::caret(remove_start),
        });
    }
    Some(FormatEdit {
        range: line_range.start..caret,
        replacement: String::new(),
        selection: Selection::caret(line_range.start),
    })
}

/// The edit Tab (`outdent` false) or Shift+Tab makes on list lines: every selected line gains
/// or loses one indentation unit. `None` unless all the selected lines are list items.
pub fn indent_edit(text: &str, selection: Selection, outdent: bool) -> Option<FormatEdit> {
    let lines = selected_lines(text, &selection.range());
    let first_line = &text[lines.first()?.clone()];
    let (_, quote_depth) = markdown::quote_prefix(first_line);
    if !lines.iter().all(|l| {
        let raw = &text[l.clone()];
        let (q_len, q_d) = markdown::quote_prefix(raw);
        q_d == quote_depth && parse_marker(&raw[q_len..]).is_some()
    }) {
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
    let mut all_lines = lines.clone();
    let mut edits: Vec<PrefixEdit> = Vec::with_capacity(lines.len());
    // Track the latest assigned number at each (indent_width, delimiter) for ordered items.
    let mut counters: Vec<(usize, char, u64)> = Vec::new();
    let mut touched_old_levels: Vec<(usize, char)> = Vec::new();
    let mut any_indent_change = false;

    let set_counter = |counters: &mut Vec<(usize, char, u64)>, w: usize, d: char, val: u64| {
        if let Some(entry) = counters.iter_mut().find(|(iw, id, _)| *iw == w && *id == d) {
            entry.2 = val;
        } else {
            counters.push((w, d, val));
        }
    };
    let get_counter = |counters: &[(usize, char, u64)], w: usize, d: char| -> Option<u64> {
        counters
            .iter()
            .find(|(iw, id, _)| *iw == w && *id == d)
            .map(|(_, _, v)| *v)
    };

    for l in &lines {
        let raw = &text[l.clone()];
        let (q_len, _) = markdown::quote_prefix(raw);
        let q_prefix = &raw[..q_len];
        let line = &raw[q_len..];
        let m = parse_marker(line)?;
        let old_indent = &line[..m.indent_len];
        let old_width = indent_width(old_indent);
        let (remove_len, add_str, new_indent): (usize, String, String) = if outdent {
            let n = if line.starts_with('\t') {
                1
            } else {
                line.chars().take_while(|&c| c == ' ').count().min(unit)
            };
            if n > 0 {
                any_indent_change = true;
            }
            (q_len + n, q_prefix.to_owned(), old_indent[n..].to_owned())
        } else {
            any_indent_change = true;
            let added = " ".repeat(unit);
            let combined = format!("{added}{old_indent}");
            (q_len, format!("{q_prefix}{added}"), combined)
        };
        let new_width = indent_width(&new_indent);

        if let Bullet::Number { delimiter, .. } = m.bullet {
            if !touched_old_levels
                .iter()
                .any(|&(w, d)| w == old_width && d == delimiter)
            {
                let before_old =
                    prev_ordered_number(text, lines[0].start, old_width, delimiter, quote_depth)
                        .unwrap_or(0);
                set_counter(&mut counters, old_width, delimiter, before_old);
                touched_old_levels.push((old_width, delimiter));
            }
            let next_num = match get_counter(&counters, new_width, delimiter) {
                Some(prev) => prev + 1,
                None => prev_ordered_number(text, l.start, new_width, delimiter, quote_depth)
                    .map_or(1, |prev| prev + 1),
            };
            set_counter(&mut counters, new_width, delimiter, next_num);
            // Reset deeper counters whenever we emit an item at `new_width`.
            counters.retain(|(iw, _, _)| *iw <= new_width);
            edits.push(PrefixEdit {
                line_start: l.start,
                old_len: q_len + m.indent_len + m.bullet_len,
                new: format!("{q_prefix}{new_indent}{next_num}{delimiter}"),
            });
        } else {
            edits.push(PrefixEdit {
                line_start: l.start,
                old_len: remove_len,
                new: add_str,
            });
        }
    }
    if outdent && !any_indent_change {
        return None;
    }

    // Renumber contiguous following sibling ordered items affected by the indent change.
    if !counters.is_empty()
        && let Some(last) = lines.last()
    {
        let min_level = counters.iter().map(|(w, _, _)| *w).min().unwrap_or(0);
        let mut pos = last.end;
        while pos < text.len() {
            if text.as_bytes()[pos] != b'\n' {
                break;
            }
            pos += 1;
            let le = text[pos..].find('\n').map_or(text.len(), |i| pos + i);
            let raw = &text[pos..le];
            let (q_len, q_d) = markdown::quote_prefix(raw);
            if q_d != quote_depth {
                break;
            }
            let q_prefix = &raw[..q_len];
            let line = &raw[q_len..];
            if line.trim().is_empty() {
                break;
            }
            if let Some(m) = parse_marker(line) {
                let w = indent_width(&line[..m.indent_len]);
                if w < min_level {
                    break;
                }
                if let Bullet::Number { n, delimiter } = m.bullet
                    && let Some(prev) = get_counter(&counters, w, delimiter)
                {
                    let expected = prev + 1;
                    set_counter(&mut counters, w, delimiter, expected);
                    counters.retain(|(iw, _, _)| *iw <= w);
                    if n != expected {
                        all_lines.push(pos..le);
                        edits.push(PrefixEdit {
                            line_start: pos,
                            old_len: q_len + m.indent_len + m.bullet_len,
                            new: format!(
                                "{q_prefix}{}{expected}{delimiter}",
                                &line[..m.indent_len]
                            ),
                        });
                    }
                } else {
                    // An unordered item at `w` resets any ordered counter at `w` or deeper.
                    counters.retain(|(iw, _, _)| *iw < w);
                    if counters.is_empty() {
                        break;
                    }
                }
            } else {
                let ws = line.len() - line.trim_start_matches([' ', '\t']).len();
                if indent_width(&line[..ws]) <= min_level {
                    break;
                }
            }
            pos = le;
        }
    }

    Some(apply_prefixes(text, &all_lines, &edits, selection))
}

/// Indents (`outdent` false) or outdents every line touched by `selection`, regardless of whether
/// the lines are list items (used for Source-mode selection Tab / Shift+Tab). Blank lines inside a
/// multi-line selection are left untouched when indenting.
pub fn indent_lines_edit(text: &str, selection: Selection, outdent: bool) -> Option<FormatEdit> {
    let lines = selected_lines(text, &selection.range());
    if lines.is_empty() {
        return None;
    }
    let unit = markdown::indent_unit(text);
    let pad = " ".repeat(unit);
    let multi = lines.len() > 1;
    let mut edits: Vec<PrefixEdit> = Vec::with_capacity(lines.len());
    let mut changed = false;

    for l in &lines {
        let line = &text[l.clone()];
        if outdent {
            let n = if line.starts_with('\t') {
                1
            } else {
                line.chars().take_while(|&c| c == ' ').count().min(unit)
            };
            if n > 0 {
                changed = true;
            }
            edits.push(PrefixEdit {
                line_start: l.start,
                old_len: n,
                new: String::new(),
            });
        } else if multi && line.is_empty() {
            edits.push(PrefixEdit {
                line_start: l.start,
                old_len: 0,
                new: String::new(),
            });
        } else {
            changed = true;
            edits.push(PrefixEdit {
                line_start: l.start,
                old_len: 0,
                new: pad.clone(),
            });
        }
    }
    if !changed {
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

    fn backspace(src: &str) -> Option<String> {
        let (text, at) = caret(src);
        backspace_edit(&text, Selection::caret(at)).map(|e| after(&text, &e))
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
    fn enter_inside_indented_code_block_preserves_list_indent() {
        assert_eq!(
            enter("1. Macos\n    ```bash\n    ‸xcode-select --install\n    ```").as_deref(),
            Some("1. Macos\n    ```bash\n    \n    ‸xcode-select --install\n    ```")
        );
        // After the closing fence, Enter inserts a plain newline to exit the block.
        assert_eq!(
            enter("1. Macos\n    ```bash\n    xcode-select --install\n    ```‸"),
            None
        );
    }

    #[test]
    fn backspace_in_indented_code_block_joins_lines_in_one_press() {
        assert_eq!(
            backspace("1. Macos\n    ```bash\n    line1\n    ‸line2\n    ```").as_deref(),
            Some("1. Macos\n    ```bash\n    line1‸line2\n    ```")
        );
        // Extra indentation owned by the code itself still deletes one space normally.
        assert_eq!(
            backspace("1. Macos\n    ```bash\n    line1\n        ‸line2\n    ```"),
            None
        );
    }

    #[test]
    fn backspace_on_list_marker_deletes_empty_row_or_strips_marker() {
        assert_eq!(backspace("1. Linux\n2. ‸").as_deref(), Some("1. Linux‸"));
        assert_eq!(
            backspace("1. Linux\n    1. ‸").as_deref(),
            Some("1. Linux‸")
        );
        assert_eq!(backspace("- ‸").as_deref(), Some("‸"));
        assert_eq!(backspace("1. Linux\n- [ ] ‸").as_deref(), Some("1. Linux‸"));
        assert_eq!(
            backspace("1. Linux\n2. ‸Macos").as_deref(),
            Some("1. Linux\n‸Macos")
        );
    }

    #[test]
    fn enter_with_a_selection_replaces_it_first() {
        let edit = enter_edit("- abc", Selection { anchor: 3, head: 4 }).unwrap();
        assert_eq!(after("- abc", &edit), "- a\n- ‸c");
    }

    #[test]
    fn tab_indents_list_lines_only() {
        assert_eq!(indent("- a‸", false).as_deref(), Some("    - a‸"));
        // the file already indents by two, so Tab keeps two
        assert_eq!(
            indent("- a‸\n  - b", false).as_deref(),
            Some("  - a‸\n  - b")
        );
        assert_eq!(indent("x‸", false), None);
        assert_eq!(indent("1. a‸", false).as_deref(), Some("    1. a‸"));
    }

    #[test]
    fn tab_and_shift_tab_renumber_ordered_lists() {
        // Indenting `2. ` after `1. Linux` creates a 4-space nested `1. `
        assert_eq!(
            indent("1. Linux\n2. ‸", false).as_deref(),
            Some("1. Linux\n    1. ‸")
        );
        // Indenting middle item renumbers following siblings too
        assert_eq!(
            indent("1. Linux\n2. Ubuntu‸\n3. Macos", false).as_deref(),
            Some("1. Linux\n    1. Ubuntu‸\n2. Macos")
        );
        // Outdenting restores numbering
        assert_eq!(
            indent("1. Linux\n    1. Ubuntu‸\n2. Macos", true).as_deref(),
            Some("1. Linux\n2. Ubuntu‸\n3. Macos")
        );
        // Enter on empty nested ordered item outdents and renumbers to parent's next
        assert_eq!(
            enter("1. Linux\n2. Macos\n    1. ‸").as_deref(),
            Some("1. Linux\n2. Macos\n3. ‸")
        );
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
        assert_eq!(out, "    - a\n    - b\n    - c");
        assert_eq!(&out[edit.selection.range()], "- a\n    - b\n    - c");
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
        assert_eq!(d.text(), "    - 你好");
        assert!(d.indent(true, now));
        assert_eq!(d.text(), "- 你好");
        assert!(!d.indent(true, now));
        // a plain line gets a plain newline
        let mut p = Document::from_bytes(b"para").unwrap();
        p.set_selection(Selection::caret(4));
        p.enter(now);
        assert_eq!(p.text(), "para\n");
    }

    #[test]
    fn callout_nested_list_and_code_editing() {
        // Enter continues list/task items inside a callout
        assert_eq!(
            enter("> [!tip] T\n> - one‸").as_deref(),
            Some("> [!tip] T\n> - one\n> - ‸")
        );
        assert_eq!(
            enter("> [!tip] T\n> - [x] done‸").as_deref(),
            Some("> [!tip] T\n> - [x] done\n> - [ ] ‸")
        );
        // Empty list item inside a callout exits the list but stays in the callout
        assert_eq!(
            enter("> [!tip] T\n> - ‸").as_deref(),
            Some("> [!tip] T\n> ‸")
        );
        // Tab / Shift+Tab indents and outdents list items inside a callout
        assert_eq!(
            indent("> [!tip] T\n> - a\n> - b‸", false).as_deref(),
            Some("> [!tip] T\n> - a\n>     - b‸")
        );
        assert_eq!(
            indent("> [!tip] T\n> - a\n>   - b‸", true).as_deref(),
            Some("> [!tip] T\n> - a\n> - b‸")
        );
        // Enter inside a fenced code block inside a callout keeps `> `
        assert_eq!(
            enter("> [!tip] T\n> ```rust\n> let a = 1;‸\n> ```").as_deref(),
            Some("> [!tip] T\n> ```rust\n> let a = 1;\n> ‸\n> ```")
        );
    }

    #[test]
    fn indent_lines_indents_and_outdents_arbitrary_selected_lines() {
        let text = "alpha\n\nbeta";
        let sel = Selection {
            anchor: 0,
            head: text.len(),
        };
        let edit = indent_lines_edit(text, sel, false).unwrap();
        let mut out = text.to_owned();
        out.replace_range(edit.range, &edit.replacement);
        assert_eq!(out, "    alpha\n\n    beta");
        assert!(!edit.selection.is_empty());

        let outdent = indent_lines_edit(&out, edit.selection, true).unwrap();
        let mut back = out.clone();
        back.replace_range(outdent.range, &outdent.replacement);
        assert_eq!(back, "alpha\n\nbeta");
        assert_eq!(indent_lines_edit(&back, outdent.selection, true), None);
    }
}
