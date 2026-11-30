//! Toolbar formatting: the text edits behind the bold, italic, heading, list, ... buttons.

use std::ops::Range;

use crate::{Selection, motion};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    Bold,
    Italic,
    Strike,
    Highlight,
    Code,
    Heading,
    List,
    Task,
    Link,
}

/// A replacement of `range` by `replacement`, and the selection to show afterwards (in the
/// text after the edit).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FormatEdit {
    pub range: Range<usize>,
    pub replacement: String,
    pub selection: Selection,
}

/// The edit that applies `format` to the selection.
pub fn apply_format(text: &str, selection: Selection, format: Format) -> FormatEdit {
    match format {
        Format::Bold => toggle_inline(text, selection, "**", format),
        Format::Italic => toggle_inline(text, selection, "*", format),
        Format::Strike => toggle_inline(text, selection, "~~", format),
        Format::Highlight => toggle_inline(text, selection, "==", format),
        Format::Code => toggle_inline(text, selection, "`", format),
        Format::Heading => heading(text, selection),
        Format::List => list(text, selection),
        Format::Task => task(text, selection),
        Format::Link => link(text, selection),
    }
}

/// The replacement for the `[ ]` or `[x]` marker at `marker`: it flips.
pub fn toggle_task(text: &str, marker: Range<usize>) -> (Range<usize>, &'static str) {
    let flipped = if &text[marker.clone()] == "[ ]" {
        "[x]"
    } else {
        "[ ]"
    };
    (marker, flipped)
}

/// Whether a run of `run` marker characters can be the marker of `format`. A run of three
/// asterisks is bold and italic at once, so italic needs an odd run and bold at least two.
fn marker_run_ok(format: Format, run: usize) -> bool {
    match format {
        Format::Bold | Format::Strike | Format::Highlight => run >= 2,
        Format::Italic => run % 2 == 1,
        _ => run >= 1,
    }
}

fn toggle_inline(text: &str, selection: Selection, marker: &str, format: Format) -> FormatEdit {
    let range = selection.range();
    let n = marker.len();
    if range.is_empty() {
        return FormatEdit {
            replacement: format!("{marker}{marker}"),
            selection: Selection::caret(range.start + n),
            range,
        };
    }
    let ch = marker.chars().next().unwrap_or('*');
    let inner = &text[range.clone()];
    let lead = inner.chars().take_while(|&c| c == ch).count();
    let trail = inner.chars().rev().take_while(|&c| c == ch).count();
    if inner.len() >= 2 * n && marker_run_ok(format, lead) && marker_run_ok(format, trail) {
        // the selection includes the markers
        let kept = &inner[n..inner.len() - n];
        return FormatEdit {
            selection: Selection {
                anchor: range.start,
                head: range.start + kept.len(),
            },
            replacement: kept.to_owned(),
            range,
        };
    }
    let before = text[..range.start]
        .chars()
        .rev()
        .take_while(|&c| c == ch)
        .count();
    let after = text[range.end..].chars().take_while(|&c| c == ch).count();
    if marker_run_ok(format, before) && marker_run_ok(format, after) {
        // the markers sit just outside the selection
        let start = range.start - n;
        return FormatEdit {
            range: start..range.end + n,
            replacement: inner.to_owned(),
            selection: Selection {
                anchor: start,
                head: start + inner.len(),
            },
        };
    }
    FormatEdit {
        replacement: format!("{marker}{inner}{marker}"),
        selection: Selection {
            anchor: range.start + n,
            head: range.end + n,
        },
        range,
    }
}

/// A change to the start of one line: its first `old_len` bytes become `new`.
pub(crate) struct PrefixEdit {
    pub(crate) line_start: usize,
    pub(crate) old_len: usize,
    pub(crate) new: String,
}

/// The lines the selection touches; a selection that ends at the very start of a line does
/// not include that line.
pub(crate) fn selected_lines(text: &str, range: &Range<usize>) -> Vec<Range<usize>> {
    let first = motion::line_range(text, range.start);
    let last_pos = if range.end > range.start {
        motion::prev_grapheme(text, range.end)
    } else {
        range.start
    };
    let last = motion::line_range(text, last_pos);
    let mut lines = Vec::new();
    let mut start = first.start;
    for line in text[first.start..last.end.max(first.end)].split('\n') {
        lines.push(start..start + line.len());
        start += line.len() + 1;
    }
    lines
}

/// Applies one prefix edit per line (lines without a change use an empty edit).
pub(crate) fn apply_prefixes(
    text: &str,
    lines: &[Range<usize>],
    edits: &[PrefixEdit],
    selection: Selection,
) -> FormatEdit {
    let block = lines[0].start..lines[lines.len() - 1].end;
    let replacement = lines
        .iter()
        .zip(edits)
        .map(|(line, e)| format!("{}{}", e.new, &text[line.start + e.old_len..line.end]))
        .collect::<Vec<_>>()
        .join("\n");
    let map = |p: usize| -> usize {
        let mut delta = 0isize;
        for e in edits {
            let prefix_end = e.line_start + e.old_len;
            if p >= prefix_end {
                delta += e.new.len() as isize - e.old_len as isize;
            } else if p > e.line_start {
                let start = (e.line_start as isize + delta) as usize;
                return start + (p - e.line_start).min(e.new.len());
            } else {
                break;
            }
        }
        (p as isize + delta) as usize
    };
    FormatEdit {
        range: block,
        replacement,
        selection: Selection {
            anchor: map(selection.anchor),
            head: map(selection.head),
        },
    }
}

fn heading(text: &str, selection: Selection) -> FormatEdit {
    let line = motion::line_range(text, selection.range().start);
    let body = &text[line.clone()];
    let hashes = body.chars().take_while(|&c| c == '#').count();
    let level = if (1..=6).contains(&hashes) && body[hashes..].starts_with(' ') {
        hashes
    } else {
        0
    };
    let (old_len, new) = match level {
        0 => (0, "# "),
        1 => (2, "## "),
        2 => (3, "### "),
        n => (n + 1, ""),
    };
    apply_prefixes(
        text,
        std::slice::from_ref(&line),
        &[PrefixEdit {
            line_start: line.start,
            old_len,
            new: new.to_owned(),
        }],
        selection,
    )
}

fn list(text: &str, selection: Selection) -> FormatEdit {
    let lines = selected_lines(text, &selection.range());
    let all = lines.iter().all(|l| text[l.clone()].starts_with("- "));
    let edits: Vec<PrefixEdit> = lines
        .iter()
        .map(|l| {
            let has = text[l.clone()].starts_with("- ");
            let (old_len, new) = match (all, has) {
                (true, _) => (2, ""),
                (false, true) => (0, ""),
                (false, false) => (0, "- "),
            };
            PrefixEdit {
                line_start: l.start,
                old_len,
                new: new.to_owned(),
            }
        })
        .collect();
    apply_prefixes(text, &lines, &edits, selection)
}

fn task(text: &str, selection: Selection) -> FormatEdit {
    let lines = selected_lines(text, &selection.range());
    let edits: Vec<PrefixEdit> = lines
        .iter()
        .map(|l| {
            let body = &text[l.clone()];
            let (old_len, new) = if ["- [ ] ", "- [x] ", "- [X] "]
                .iter()
                .any(|p| body.starts_with(p))
            {
                (6, "")
            } else if body.starts_with("- ") {
                (2, "- [ ] ")
            } else {
                (0, "- [ ] ")
            };
            PrefixEdit {
                line_start: l.start,
                old_len,
                new: new.to_owned(),
            }
        })
        .collect();
    apply_prefixes(text, &lines, &edits, selection)
}

fn link(text: &str, selection: Selection) -> FormatEdit {
    let range = selection.range();
    if range.is_empty() {
        return FormatEdit {
            replacement: "[text](url)".to_owned(),
            selection: Selection {
                anchor: range.start + 1,
                head: range.start + 5,
            },
            range,
        };
    }
    let inner = &text[range.clone()];
    let url_start = range.start + 1 + inner.len() + 2;
    FormatEdit {
        replacement: format!("[{inner}](url)"),
        selection: Selection {
            anchor: url_start,
            head: url_start + 3,
        },
        range,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Document;
    use std::time::Instant;

    /// Applies the format and returns the new text and the selected text.
    fn run(text: &str, sel: (usize, usize), format: Format) -> (String, String) {
        let selection = Selection {
            anchor: sel.0,
            head: sel.1,
        };
        let edit = apply_format(text, selection, format);
        let mut out = text.to_owned();
        out.replace_range(edit.range.clone(), &edit.replacement);
        let selected = out[edit.selection.range()].to_owned();
        (out, selected)
    }

    #[test]
    fn bold_wraps_and_unwraps() {
        let (text, selected) = run("a word b", (2, 6), Format::Bold);
        assert_eq!((text.as_str(), selected.as_str()), ("a **word** b", "word"));
        let (back, selected) = run(&text, (4, 8), Format::Bold);
        assert_eq!((back.as_str(), selected.as_str()), ("a word b", "word"));
        // selecting the markers too also unwraps
        let (back, selected) = run(&text, (2, 10), Format::Bold);
        assert_eq!((back.as_str(), selected.as_str()), ("a word b", "word"));
    }

    #[test]
    fn empty_selection_inserts_a_pair() {
        let edit = apply_format("ab", Selection::caret(1), Format::Bold);
        assert_eq!(edit.replacement, "****");
        assert_eq!(edit.selection, Selection::caret(3));
        let edit = apply_format("ab", Selection::caret(1), Format::Italic);
        assert_eq!(edit.replacement, "**");
        assert_eq!(edit.selection, Selection::caret(2));
    }

    #[test]
    fn italic_strike_and_code_use_their_markers() {
        assert_eq!(run("x", (0, 1), Format::Italic).0, "*x*");
        assert_eq!(run("x", (0, 1), Format::Strike).0, "~~x~~");
        assert_eq!(run("x", (0, 1), Format::Code).0, "`x`");
        // italic on bold text adds italic instead of removing a bold marker
        assert_eq!(run("**x**", (2, 3), Format::Italic).0, "***x***");
        assert_eq!(run("***x***", (3, 4), Format::Italic).0, "**x**");
        assert_eq!(run("*x*", (1, 2), Format::Bold).0, "***x***");
    }

    #[test]
    fn heading_cycles_the_first_line_only() {
        let step = |t: &str| run(t, (0, t.len()), Format::Heading).0;
        assert_eq!(step("x"), "# x");
        assert_eq!(step("# x"), "## x");
        assert_eq!(step("## x"), "### x");
        assert_eq!(step("### x"), "x");
        assert_eq!(step("a\nb"), "# a\nb");
        assert_eq!(step("#tag"), "# #tag");
    }

    #[test]
    fn list_toggles_every_selected_line() {
        assert_eq!(run("a\n- b\nc", (0, 7), Format::List).0, "- a\n- b\n- c");
        assert_eq!(run("- a\n- b\n- c", (0, 11), Format::List).0, "a\nb\nc");
        // a selection ending at the start of a line does not include that line
        assert_eq!(run("a\nb", (0, 2), Format::List).0, "- a\nb");
    }

    #[test]
    fn task_converts_and_removes() {
        assert_eq!(run("a", (0, 1), Format::Task).0, "- [ ] a");
        assert_eq!(run("- a", (0, 3), Format::Task).0, "- [ ] a");
        assert_eq!(run("- [x] a", (0, 7), Format::Task).0, "a");
        assert_eq!(run("- [ ] a", (0, 7), Format::Task).0, "a");
    }

    #[test]
    fn link_selects_the_url() {
        let (text, selected) = run("see site", (4, 8), Format::Link);
        assert_eq!(
            (text.as_str(), selected.as_str()),
            ("see [site](url)", "url")
        );
        let (text, selected) = run("", (0, 0), Format::Link);
        assert_eq!((text.as_str(), selected.as_str()), ("[text](url)", "text"));
    }

    #[test]
    fn toggle_task_flips() {
        assert_eq!(toggle_task("- [ ] a", 2..5), (2..5, "[x]"));
        assert_eq!(toggle_task("- [x] a", 2..5), (2..5, "[ ]"));
        assert_eq!(toggle_task("- [X] a", 2..5), (2..5, "[ ]"));
    }

    #[test]
    fn format_edit_is_one_undo_step() {
        let now = Instant::now();
        let mut d = Document::from_bytes("你好 世界".as_bytes()).unwrap();
        d.set_selection(Selection { anchor: 0, head: 6 });
        d.apply_format(Format::Bold, now);
        assert_eq!(d.text(), "**你好** 世界");
        assert_eq!(d.selection(), Selection { anchor: 2, head: 8 });
        assert!(d.undo());
        assert_eq!(d.text(), "你好 世界");
        assert_eq!(d.selection(), Selection { anchor: 0, head: 6 });
    }

    #[test]
    fn highlight_toggles_wrapping_and_empty_caret() {
        assert_eq!(
            run("hello world", (0, 5), Format::Highlight),
            ("==hello== world".to_owned(), "hello".to_owned())
        );
        assert_eq!(
            run("==hello== world", (2, 7), Format::Highlight),
            ("hello world".to_owned(), "hello".to_owned())
        );
        assert_eq!(
            run("==hello== world", (0, 9), Format::Highlight),
            ("hello world".to_owned(), "hello".to_owned())
        );
        let edit = apply_format("ab", Selection::caret(1), Format::Highlight);
        assert_eq!(edit.replacement, "====");
        assert_eq!(edit.selection, Selection::caret(3));
    }
}
