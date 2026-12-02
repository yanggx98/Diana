//! Top-level Markdown blocks and their source ranges.

use std::ops::Range;

use crate::{
    FormatEdit, Selection,
    markdown::{Span, SpanKind},
};

/// A top-level block, including its final newline when present.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Block {
    pub kind: BlockKind,
    pub range: Range<usize>,
}

/// The Markdown structure of a top-level block.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BlockKind {
    Paragraph,
    Heading,
    CodeBlock,
    Quote,
    List,
    Table,
    Rule,
    Image,
    FrontMatter,
}

/// Collects top-level blocks in source order, leaving blank separators outside them.
pub fn blocks(text: &str, spans: &[Span]) -> Vec<Block> {
    let mut structural = Vec::new();
    for span in spans {
        let kind = match span.kind {
            SpanKind::Heading(_) => BlockKind::Heading,
            SpanKind::CodeBlock => BlockKind::CodeBlock,
            SpanKind::BlockQuote { .. } => BlockKind::Quote,
            SpanKind::ListItem { .. } => BlockKind::List,
            SpanKind::TableRow { .. } | SpanKind::TableDelimiter => BlockKind::Table,
            SpanKind::Rule => BlockKind::Rule,
            SpanKind::Image => BlockKind::Image,
            SpanKind::FrontMatter => BlockKind::FrontMatter,
            _ => continue,
        };
        let start = text[..span.range.start].rfind('\n').map_or(0, |i| i + 1);
        let last = text[span.range.clone()].trim_end_matches('\n').len() + span.range.start;
        let end = text[last..].find('\n').map_or(text.len(), |i| last + i + 1);
        if kind == BlockKind::Image && text[start..end].trim() != &text[span.range.clone()] {
            continue;
        }
        let priority = match kind {
            BlockKind::FrontMatter => 0,
            BlockKind::Quote | BlockKind::List => 1,
            _ => 2,
        };
        structural.push((start, priority, std::cmp::Reverse(end), kind));
    }
    structural.sort_by_key(|&(start, priority, end, _)| (start, priority, end));

    let mut result: Vec<Block> = Vec::new();
    let mut at = 0;
    for (start, _, std::cmp::Reverse(end), kind) in structural {
        if start < at {
            continue;
        }
        if let Some(previous) = result.last_mut()
            && previous.kind == kind
            && ((kind == BlockKind::List && text[at..start].trim().is_empty())
                || (kind == BlockKind::Table && at == start))
        {
            previous.range.end = end;
        } else {
            paragraphs(text, at..start, &mut result);
            result.push(Block {
                kind,
                range: start..end,
            });
        }
        at = end;
    }
    paragraphs(text, at..text.len(), &mut result);
    result
}

fn paragraphs(text: &str, range: Range<usize>, blocks: &mut Vec<Block>) {
    let mut start = range.start;
    let mut paragraph = None;
    for line in text[range].split_inclusive('\n') {
        if line.trim().is_empty() {
            if let Some(first) = paragraph.take() {
                blocks.push(Block {
                    kind: BlockKind::Paragraph,
                    range: first..start,
                });
            }
        } else {
            paragraph.get_or_insert(start);
        }
        start += line.len();
    }
    if let Some(first) = paragraph {
        blocks.push(Block {
            kind: BlockKind::Paragraph,
            range: first..start,
        });
    }
}

/// Finds the block containing a caret offset, using half-open source ranges.
pub fn block_at(blocks: &[Block], offset: usize) -> Option<usize> {
    let index = blocks
        .partition_point(|block| block.range.start <= offset)
        .checked_sub(1)?;
    (offset < blocks[index].range.end).then_some(index)
}

/// Moves a block before another block, or to the end when `to` is the block count.
pub fn move_block(text: &str, spans: &[Span], from: usize, to: usize) -> Option<FormatEdit> {
    move_in(text, &blocks(text, spans), from, to)
}

fn move_in(text: &str, blocks: &[Block], from: usize, to: usize) -> Option<FormatEdit> {
    if blocks.get(from)?.kind == BlockKind::FrontMatter
        || to > blocks.len()
        || blocks
            .get(to)
            .is_some_and(|block| block.kind == BlockKind::FrontMatter)
        || from == to
        || from + 1 == to
    {
        return None;
    }
    let first = from.min(to);
    let end = (from + 1).max(to);
    let mut order: Vec<_> = (first..end).filter(|&index| index != from).collect();
    order.insert(if from < to { end - first - 1 } else { 0 }, from);

    let before = first.checked_sub(1).map(|index| &blocks[index]);
    let after = blocks.get(end);
    let start = before.map_or(blocks[first].range.start, |block| block.range.end);
    let limit = after.map_or(text.len(), |block| block.range.start);
    let mut replacement = String::new();
    if before.is_some() {
        replacement.push('\n');
    }
    let mut selection = start;
    for (position, index) in order.iter().copied().enumerate() {
        if position > 0 {
            let previous = order[position - 1];
            if previous + 1 == index {
                replacement.push_str(&text[blocks[previous].range.end..blocks[index].range.start]);
            } else {
                replacement.push('\n');
            }
        }
        if index == from {
            selection += replacement.len();
        }
        replacement.push_str(text[blocks[index].range.clone()].trim_end_matches('\n'));
        replacement.push('\n');
    }
    if after.is_some() {
        replacement.push('\n');
    }
    Some(edit(text, start..limit, replacement, selection))
}

/// Moves the caret's block above its previous neighbor.
pub fn move_block_up(text: &str, spans: &[Span], caret: usize) -> Option<FormatEdit> {
    let blocks = blocks(text, spans);
    let from = caret_block(text, &blocks, caret)?;
    move_in(text, &blocks, from, from.checked_sub(1)?)
}

/// Moves the caret's block below its next neighbor.
pub fn move_block_down(text: &str, spans: &[Span], caret: usize) -> Option<FormatEdit> {
    let blocks = blocks(text, spans);
    let from = caret_block(text, &blocks, caret)?;
    move_in(text, &blocks, from, from + 2)
}

fn caret_block(text: &str, blocks: &[Block], caret: usize) -> Option<usize> {
    if caret == text.len() && !text.ends_with('\n') {
        return block_at(blocks, caret.checked_sub(1)?);
    }
    block_at(blocks, caret)
}

/// Inserts a copy after the selected block and places the caret at the copy.
pub fn duplicate_block(text: &str, spans: &[Span], index: usize) -> Option<FormatEdit> {
    let blocks = blocks(text, spans);
    let block = movable(&blocks, index)?;
    let source = &text[block.range.clone()];
    let start = block.range.end;
    let prefix = if source.ends_with('\n') { "\n" } else { "\n\n" };
    let suffix = if source.ends_with('\n') { "\n" } else { "" };
    let replacement = format!("{prefix}{}{suffix}", source.trim_end_matches('\n'));
    Some(edit(text, start..start, replacement, start + prefix.len()))
}

/// Target block kind for a "Turn into" structural conversion.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TurnInto {
    Paragraph,
    Heading(u8),
    Bullet,
    Numbered,
    Task,
    Quote,
    Callout,
    CodeBlock,
}

/// Whether a block of `kind` can be converted via [`turn_into`].
pub fn can_turn_into(kind: BlockKind) -> bool {
    matches!(
        kind,
        BlockKind::Paragraph
            | BlockKind::Heading
            | BlockKind::Quote
            | BlockKind::List
            | BlockKind::CodeBlock
    )
}

/// Converts top-level block `index` into `target`, stripping its previous block prefix/fence and
/// applying the new one. Returns `None` when the block is not convertible or already matches.
pub fn turn_into(text: &str, spans: &[Span], index: usize, target: TurnInto) -> Option<FormatEdit> {
    let blocks = blocks(text, spans);
    let block = blocks.get(index)?;
    if !can_turn_into(block.kind) {
        return None;
    }
    let raw = &text[block.range.clone()];
    let has_trailing_nl = raw.ends_with('\n');
    let body = raw.strip_suffix('\n').unwrap_or(raw);
    let inner_lines = strip_block_syntax(block.kind, body);

    let mut converted = match target {
        TurnInto::Paragraph => inner_lines.join("\n"),
        TurnInto::Heading(level) => {
            let level = level.clamp(1, 6) as usize;
            let hashes = "#".repeat(level);
            let joined = inner_lines
                .iter()
                .map(|l| l.trim())
                .filter(|l| !l.is_empty())
                .collect::<Vec<_>>()
                .join(" ");
            format!("{hashes} {joined}")
        }
        TurnInto::Bullet => inner_lines
            .iter()
            .map(|l| format!("- {l}"))
            .collect::<Vec<_>>()
            .join("\n"),
        TurnInto::Numbered => inner_lines
            .iter()
            .enumerate()
            .map(|(i, l)| format!("{}. {l}", i + 1))
            .collect::<Vec<_>>()
            .join("\n"),
        TurnInto::Task => inner_lines
            .iter()
            .map(|l| format!("- [ ] {l}"))
            .collect::<Vec<_>>()
            .join("\n"),
        TurnInto::Quote => inner_lines
            .iter()
            .map(|l| {
                if l.is_empty() {
                    ">".to_owned()
                } else {
                    format!("> {l}")
                }
            })
            .collect::<Vec<_>>()
            .join("\n"),
        TurnInto::Callout => {
            let mut out = vec!["> [!NOTE]".to_owned()];
            for l in &inner_lines {
                if l.is_empty() {
                    out.push(">".to_owned());
                } else {
                    out.push(format!("> {l}"));
                }
            }
            out.join("\n")
        }
        TurnInto::CodeBlock => format!("```\n{}\n```", inner_lines.join("\n")),
    };
    if has_trailing_nl {
        converted.push('\n');
    }
    if converted == raw {
        return None;
    }
    let caret = block.range.start + converted.trim_end_matches('\n').len();
    Some(edit(text, block.range.clone(), converted, caret))
}

fn strip_block_syntax(kind: BlockKind, body: &str) -> Vec<String> {
    match kind {
        BlockKind::CodeBlock => {
            let lines: Vec<&str> = body.split('\n').collect();
            let start = usize::from(lines.first().is_some_and(|l| {
                l.trim_start().starts_with("```") || l.trim_start().starts_with("~~~")
            }));
            let end = if lines.len() > start
                && lines.last().is_some_and(|l| {
                    l.trim().chars().all(|c| c == '`' || c == '~') && l.trim().len() >= 3
                }) {
                lines.len() - 1
            } else {
                lines.len()
            };
            lines[start..end].iter().map(|l| (*l).to_owned()).collect()
        }
        BlockKind::Heading => {
            let line = body.trim_start();
            let stripped = line
                .trim_start_matches('#')
                .strip_prefix(' ')
                .unwrap_or_else(|| line.trim_start_matches('#'))
                .trim_end();
            vec![stripped.to_owned()]
        }
        BlockKind::Quote => {
            let raw_lines: Vec<&str> = body.split('\n').collect();
            let mut lines: Vec<String> = Vec::with_capacity(raw_lines.len());
            for (idx, l) in raw_lines.iter().enumerate() {
                if idx == 0
                    && let Some(header) = crate::callout::parse_header_line(l)
                {
                    if !header.title.is_empty() {
                        lines.push(header.title);
                    }
                    continue;
                }
                let s = l.trim_start();
                let s = s.strip_prefix('>').unwrap_or(s);
                lines.push(s.strip_prefix(' ').unwrap_or(s).to_owned());
            }
            if lines.is_empty() {
                lines.push(String::new());
            }
            lines
        }
        BlockKind::List => body
            .split('\n')
            .map(|l| strip_list_marker(l).to_owned())
            .collect(),
        _ => body.split('\n').map(str::to_owned).collect(),
    }
}

fn strip_list_marker(line: &str) -> &str {
    let s = line.trim_start();
    if let Some(rest) = s
        .strip_prefix("- ")
        .or_else(|| s.strip_prefix("* "))
        .or_else(|| s.strip_prefix("+ "))
    {
        return rest
            .strip_prefix("[ ] ")
            .or_else(|| rest.strip_prefix("[x] "))
            .or_else(|| rest.strip_prefix("[X] "))
            .unwrap_or(rest);
    }
    let digits = s.bytes().take_while(|b| b.is_ascii_digit()).count();
    if digits > 0
        && let Some(rest) = s[digits..]
            .strip_prefix(". ")
            .or_else(|| s[digits..].strip_prefix(") "))
    {
        return rest;
    }
    s
}

/// Deletes the selected block and its following separator, or the preceding separator at EOF.
pub fn delete_block(text: &str, spans: &[Span], index: usize) -> Option<FormatEdit> {
    let blocks = blocks(text, spans);
    let block = movable(&blocks, index)?;
    let previous = index.checked_sub(1).and_then(|i| blocks.get(i));
    if let (Some(previous), Some(next)) = (previous, blocks.get(index + 1)) {
        return Some(edit(
            text,
            previous.range.end..next.range.start,
            "\n".to_owned(),
            previous.range.end + 1,
        ));
    }
    let (range, caret) = if let Some(next) = blocks.get(index + 1) {
        (block.range.start..next.range.start, block.range.start)
    } else if let Some(previous) = previous {
        (previous.range.end..text.len(), previous.range.start)
    } else {
        (0..text.len(), 0)
    };
    Some(edit(text, range, String::new(), caret))
}

fn movable(blocks: &[Block], index: usize) -> Option<&Block> {
    blocks
        .get(index)
        .filter(|block| block.kind != BlockKind::FrontMatter)
}

fn edit(text: &str, mut range: Range<usize>, mut replacement: String, caret: usize) -> FormatEdit {
    // Strip equal leading and trailing characters while keeping UTF-8 boundaries.
    let common = |left: &str, right: &str, reverse| {
        if reverse {
            left.chars()
                .rev()
                .zip(right.chars().rev())
                .take_while(|(a, b)| a == b)
                .map(|(c, _)| c.len_utf8())
                .sum::<usize>()
        } else {
            left.chars()
                .zip(right.chars())
                .take_while(|(a, b)| a == b)
                .map(|(c, _)| c.len_utf8())
                .sum::<usize>()
        }
    };
    let prefix = common(&text[range.clone()], &replacement, false);
    range.start += prefix;
    let suffix = common(&text[range.clone()], &replacement[prefix..], true);
    range.end -= suffix;
    replacement.truncate(replacement.len() - suffix);
    replacement.drain(..prefix);
    FormatEdit {
        range,
        replacement,
        selection: Selection::caret(caret),
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::markdown::parse;

    fn split(text: &str) -> Vec<(BlockKind, &str)> {
        blocks(text, &parse(text))
            .into_iter()
            .map(|block| (block.kind, &text[block.range]))
            .collect()
    }

    #[test]
    fn mixed_blocks_keep_their_source_lines() {
        use BlockKind::*;
        let expected = [
            (FrontMatter, "---\ntags: [test]\n---\n"),
            (Heading, "# Heading\n"),
            (Paragraph, "Two\nlines\n"),
            (CodeBlock, "```\na\n\nb\n```\n"),
            (Quote, "> A\n>\n> B\n"),
            (List, "- one\n  - child\n\n- two\n  continuation\n"),
            (Table, "| A |\n|---|\n| B |\n"),
            (Image, "![alt](local.png)\n"),
            (Rule, "***\n"),
            (Paragraph, "an inline ![alt](local.png) and text"),
        ];
        let text = expected.map(|(_, source)| source).join("\n");
        assert_eq!(split(&text), expected);
    }

    #[test]
    fn empty_and_single_block() {
        assert!(split("").is_empty());
        assert!(split(" \n\t\n").is_empty());
        assert_eq!(split("中文"), [(BlockKind::Paragraph, "中文")]);
        assert_eq!(split("# Title\n"), [(BlockKind::Heading, "# Title\n")]);
    }
    fn apply(text: &str, edit: Option<FormatEdit>) -> (String, usize) {
        let mut document = crate::Document::from_bytes(text.as_bytes()).unwrap();
        document.apply_edit(edit.unwrap(), std::time::Instant::now());
        let result = (document.text().to_owned(), document.selection().head);
        assert!(document.undo());
        assert_eq!(document.text(), text);
        result
    }

    #[test]
    fn moves_keep_blocks_separate_and_preserve_unaffected_gaps() {
        let text = "one\n\n\n# Two\n\nthree\n\n\n# Four\n";
        let spans = parse(text);
        assert_eq!(
            apply(text, move_block(text, &spans, 0, 4)),
            ("# Two\n\nthree\n\n\n# Four\n\none\n".into(), 23)
        );
        assert_eq!(
            apply(text, move_block(text, &spans, 3, 0)),
            ("# Four\n\none\n\n\n# Two\n\nthree\n".into(), 0)
        );
        assert_eq!(
            apply(text, move_block_down(text, &spans, 1)).0,
            "# Two\n\none\n\nthree\n\n\n# Four\n"
        );
        assert_eq!(
            apply(text, move_block_up(text, &spans, 8)).0,
            "# Two\n\none\n\nthree\n\n\n# Four\n"
        );
        assert_eq!(move_block(text, &spans, 0, 0), None);
        assert_eq!(move_block(text, &spans, 0, 1), None);
        assert_eq!(move_block_down(text, &spans, 4), None);
        let plain = "中文\n\nsecond";
        assert_eq!(
            apply(plain, move_block_up(plain, &parse(plain), plain.len())),
            ("second\n\n中文\n".into(), 0)
        );
    }

    #[test]
    fn front_matter_is_fixed() {
        let text = "---\ntags: [test]\n---\n\n# One\n\n# Two\n";
        let spans = parse(text);
        assert_eq!(move_block(text, &spans, 0, 3), None);
        assert_eq!(move_block(text, &spans, 1, 0), None);
        assert_eq!(duplicate_block(text, &spans, 0), None);
        assert_eq!(delete_block(text, &spans, 0), None);
    }

    #[test]
    fn duplicates_and_deletes_first_middle_last_and_only_blocks() {
        let text = "first\n# Middle\nlast";
        let spans = parse(text);
        for (index, expected) in [
            "first\n\nfirst\n# Middle\nlast",
            "first\n# Middle\n\n# Middle\nlast",
            "first\n# Middle\nlast\n\nlast",
        ]
        .into_iter()
        .enumerate()
        {
            assert_eq!(
                apply(text, duplicate_block(text, &spans, index)).0,
                expected
            );
        }
        for (index, expected) in ["# Middle\nlast", "first\n\nlast", "first\n# Middle\n"]
            .into_iter()
            .enumerate()
        {
            assert_eq!(apply(text, delete_block(text, &spans, index)).0, expected);
        }
        assert_eq!(
            apply("only", duplicate_block("only", &[], 0)),
            ("only\n\nonly".into(), 6)
        );
        assert_eq!(
            apply("only", delete_block("only", &[], 0)),
            (String::new(), 0)
        );
    }

    #[test]
    fn turn_into_converts_between_block_kinds() {
        let apply_turn = |text: &str, target: TurnInto| {
            let edit = turn_into(text, &parse(text), 0, target).expect("edit");
            let mut out = text.to_owned();
            out.replace_range(edit.range, &edit.replacement);
            out
        };
        assert_eq!(apply_turn("Hello\n", TurnInto::Heading(2)), "## Hello\n");
        assert_eq!(apply_turn("## Hello\n", TurnInto::Paragraph), "Hello\n");
        assert_eq!(apply_turn("one\ntwo\n", TurnInto::Bullet), "- one\n- two\n");
        assert_eq!(
            apply_turn("- [x] one\n- [ ] two\n", TurnInto::Numbered),
            "1. one\n2. two\n"
        );
        assert_eq!(apply_turn("> quoted\n", TurnInto::Task), "- [ ] quoted\n");
        assert_eq!(
            apply_turn("let x = 1;\n", TurnInto::CodeBlock),
            "```\nlet x = 1;\n```\n"
        );
        assert_eq!(
            apply_turn("```rust\nlet x = 1;\n```\n", TurnInto::Paragraph),
            "let x = 1;\n"
        );
        assert_eq!(
            apply_turn("Hello\nWorld\n", TurnInto::Callout),
            "> [!NOTE]\n> Hello\n> World\n"
        );
        assert_eq!(
            apply_turn("> [!TIP] Heads up\n> Read this\n", TurnInto::Paragraph),
            "Heads up\nRead this\n"
        );
        assert_eq!(
            apply_turn("> [!NOTE]\n> Body only\n", TurnInto::Bullet),
            "- Body only\n"
        );
        let fm = "---\ntags: [a]\n---\nbody";
        assert_eq!(turn_into(fm, &parse(fm), 0, TurnInto::Paragraph), None);
    }
}
