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
}
