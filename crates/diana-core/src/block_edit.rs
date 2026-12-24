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

/// Collects structural blocks (including individual list items and nested blocks inside list
/// items) in disjoint source order, leaving blank separators outside them.
pub fn blocks(text: &str, spans: &[Span]) -> Vec<Block> {
    let line_span = |range: &Range<usize>| -> Range<usize> {
        let start = text[..range.start].rfind('\n').map_or(0, |i| i + 1);
        let last = text[range.clone()].trim_end_matches('\n').len() + range.start;
        let end = text[last..].find('\n').map_or(text.len(), |i| last + i + 1);
        start..end
    };

    // Plain blockquotes and front matter stay atomic. Callouts split into their header line plus
    // independent child blocks so blocks can be dragged into, within, and out of callouts.
    let mut atomic: Vec<Range<usize>> = Vec::new();
    for span in spans {
        if matches!(span.kind, SpanKind::FrontMatter)
            || (matches!(span.kind, SpanKind::BlockQuote { .. }) && span.callout.is_none())
        {
            atomic.push(line_span(&span.range));
        }
    }
    let inside_atomic = |r: &Range<usize>| {
        atomic
            .iter()
            .any(|a| a.start <= r.start && r.end <= a.end && (a.start < r.start || r.end < a.end))
    };

    let mut raw_spans: Vec<(Range<usize>, BlockKind)> = Vec::new();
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
        let mut r = line_span(&span.range);
        if kind == BlockKind::Quote && span.callout.is_some() {
            // Expose only the callout's header line as the Quote block; its body lines become
            // individual child blocks below it.
            let header_end = text[r.start..]
                .find('\n')
                .map_or(r.end, |i| (r.start + i + 1).min(r.end));
            r.end = header_end;
        }
        if kind == BlockKind::Image {
            let line = &text[r.clone()];
            let (q_len, _) = crate::markdown::quote_prefix(line);
            if line[q_len..].trim() != &text[span.range.clone()] {
                continue;
            }
        }
        if inside_atomic(&r) {
            continue;
        }
        raw_spans.push((r, kind));
    }

    // Trim each list item's range before its first nested structural child (nested list item,
    // code block, card, table, quote, standalone image, or rule) so nested blocks are their own
    // independently controllable blocks.
    let child_starts: Vec<usize> = raw_spans.iter().map(|(r, _)| r.start).collect();
    let mut structural = Vec::with_capacity(raw_spans.len());
    for (mut r, kind) in raw_spans {
        if kind == BlockKind::List
            && let Some(first_child) = child_starts
                .iter()
                .copied()
                .filter(|&cs| cs > r.start && cs < r.end)
                .min()
        {
            // Trim trailing blank lines between the list item's text and its first child block.
            let mut trimmed = first_child;
            while trimmed > r.start {
                let prev_end = trimmed - 1; // byte before '\n'
                let prev_start = text[..prev_end].rfind('\n').map_or(0, |i| i + 1);
                if text[prev_start..prev_end].trim().is_empty() && prev_start >= r.start {
                    trimmed = prev_start;
                } else {
                    break;
                }
            }
            if trimmed > r.start {
                r.end = trimmed;
            }
        }
        let priority = match kind {
            BlockKind::FrontMatter => 0,
            BlockKind::Quote => 1,
            BlockKind::List => 2,
            _ => 3,
        };
        structural.push((r.start, priority, std::cmp::Reverse(r.end), kind));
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
            && kind == BlockKind::Table
            && at == start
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
        let (q_len, _) = crate::markdown::quote_prefix(line);
        if line[q_len..].trim().is_empty() {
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

/// Explicit drop destination for a block drag.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DropTarget {
    /// Insert at the document's top level before `before` (or at the end when `before == blocks.len()`).
    TopLevel { before: usize },
    /// Insert inside the callout whose header is at `callout`, before block index `before`
    /// (which may be the exclusive end of the callout's children to append at the end).
    InsideCallout { callout: usize, before: usize },
}

/// Moves a block before another block, or to the end when `to` is the block count.
pub fn move_block(text: &str, spans: &[Span], from: usize, to: usize) -> Option<FormatEdit> {
    move_in(text, &blocks(text, spans), from, to, false)
}

/// Moves a block to an explicit [`DropTarget`].
pub fn move_block_to(
    text: &str,
    spans: &[Span],
    from: usize,
    target: DropTarget,
) -> Option<FormatEdit> {
    let blocks = blocks(text, spans);
    match target {
        DropTarget::TopLevel { before } => move_in_explicit(text, &blocks, from, before, false),
        DropTarget::InsideCallout { callout, before } => {
            if !blocks
                .get(callout)
                .is_some_and(|b| is_callout_header(text, b))
            {
                return None;
            }
            let group_end = callout_group_end(text, &blocks, callout);
            if before <= callout || before > group_end {
                return None;
            }
            move_in_explicit(text, &blocks, from, before, true)
        }
    }
}

/// Moves a block to slot `to`. When `into_callout` is true and the block immediately before `to`
/// belongs to a callout, the moved block is appended inside that callout instead of outside after
/// it.
pub fn move_block_into_callout(
    text: &str,
    spans: &[Span],
    from: usize,
    to: usize,
    into_callout: bool,
) -> Option<FormatEdit> {
    move_in(text, &blocks(text, spans), from, to, into_callout)
}

fn leading_ws(s: &str) -> &str {
    let n = s.bytes().take_while(|b| matches!(b, b' ' | b'\t')).count();
    &s[..n]
}

fn ws_cols(s: &str) -> usize {
    s.chars().map(|c| if c == '\t' { 4 } else { 1 }).sum()
}

fn is_callout_header(text: &str, block: &Block) -> bool {
    if block.kind != BlockKind::Quote {
        return false;
    }
    let first = text[block.range.clone()].lines().next().unwrap_or("");
    crate::callout::parse_header_line(first).is_some()
}

/// True when `block` is a fenced ` ```card ` or ` ```bookmark ` link card block.
fn is_card_block(text: &str, block: &Block) -> bool {
    if block.kind != BlockKind::CodeBlock {
        return false;
    }
    let first = text[block.range.clone()].lines().next().unwrap_or("");
    let (q_len, _) = crate::markdown::quote_prefix(first);
    let trimmed = first[q_len..].trim_start();
    let Some(fence) = trimmed.chars().next().filter(|&c| c == '`' || c == '~') else {
        return false;
    };
    let lang = trimmed
        .trim_start_matches(fence)
        .split_whitespace()
        .next()
        .unwrap_or("");
    lang.eq_ignore_ascii_case("card") || lang.eq_ignore_ascii_case("bookmark")
}

fn quote_prefix_of<'a>(text: &'a str, block: &Block) -> &'a str {
    let slice = &text[block.range.clone()];
    let first_end = slice.find('\n').unwrap_or(slice.len());
    let (q_len, _) = crate::markdown::quote_prefix(&slice[..first_end]);
    &slice[..q_len]
}

fn gap_stays_in_quote(text: &str, gap: Range<usize>) -> bool {
    text[gap]
        .lines()
        .all(|l| crate::markdown::quote_prefix(l).1 > 0)
}

/// Exclusive block index of all contiguous blocks belonging to the callout starting at `header_idx`.
fn callout_group_end(text: &str, blocks: &[Block], header_idx: usize) -> usize {
    let mut end = header_idx + 1;
    while end < blocks.len() {
        let prev = &blocks[end - 1];
        let cur = &blocks[end];
        if quote_prefix_of(text, cur).is_empty()
            || is_callout_header(text, cur)
            || !gap_stays_in_quote(text, prev.range.end..cur.range.start)
        {
            break;
        }
        end += 1;
    }
    end
}

/// Re-quotes and re-indents every line of `raw` from `(old_quote, old_indent)` to
/// `(new_quote, new_indent)`. Blank lines inside a quote become `>` so the callout never splits.
fn requote_and_reindent(
    raw: &str,
    old_quote: &str,
    old_indent: &str,
    new_quote: &str,
    new_indent: &str,
) -> String {
    if old_quote == new_quote && old_indent == new_indent {
        return raw.to_owned();
    }
    let old_q_depth = old_quote.matches('>').count();
    let old_cols = ws_cols(old_indent);
    raw.split('\n')
        .map(|line| {
            let after_q = if old_q_depth > 0 {
                let q = crate::markdown::quote_prefix_up_to(line, old_q_depth);
                &line[q..]
            } else {
                line
            };
            if after_q.trim().is_empty() {
                return if new_quote.is_empty() {
                    String::new()
                } else {
                    new_quote.trim_end().to_owned()
                };
            }
            let stripped = if let Some(rest) = after_q.strip_prefix(old_indent) {
                rest
            } else {
                let mut cols = 0usize;
                let mut cut = 0usize;
                for (rel, ch) in after_q.char_indices() {
                    let step = match ch {
                        ' ' => 1,
                        '\t' => 4,
                        _ => break,
                    };
                    if cols + step > old_cols {
                        break;
                    }
                    cols += step;
                    cut = rel + ch.len_utf8();
                    if cols == old_cols {
                        break;
                    }
                }
                &after_q[cut..]
            };
            format!("{new_quote}{new_indent}{stripped}")
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// True when `blocks[idx]` belongs to a callout (either its header or one of its body blocks).
fn in_callout(text: &str, blocks: &[Block], idx: usize) -> bool {
    if quote_prefix_of(text, &blocks[idx]).is_empty() {
        return false;
    }
    let mut i = idx;
    loop {
        if is_callout_header(text, &blocks[i]) {
            return true;
        }
        if i == 0 {
            return false;
        }
        let prev = &blocks[i - 1];
        if quote_prefix_of(text, prev).is_empty()
            || !gap_stays_in_quote(text, prev.range.end..blocks[i].range.start)
        {
            return false;
        }
        i -= 1;
    }
}

/// Returns `"> "` when slot `to` lies inside a callout (between two blocks of the same callout, or
/// at the end of a callout when `into_callout` is true), or `""` when outside a callout.
fn target_quote_for_move(
    text: &str,
    blocks: &[Block],
    moving: &Range<usize>,
    to: usize,
    into_callout: bool,
) -> &'static str {
    let prev = (0..to).rev().find(|i| !moving.contains(i));
    let next = (to..blocks.len()).find(|i| !moving.contains(i));
    if let (Some(pi), Some(ni)) = (prev, next) {
        let prev_blk = &blocks[pi];
        let next_blk = &blocks[ni];
        if !quote_prefix_of(text, prev_blk).is_empty()
            && !quote_prefix_of(text, next_blk).is_empty()
            && !is_callout_header(text, next_blk)
            && gap_stays_in_quote(text, prev_blk.range.end..next_blk.range.start)
        {
            return "> ";
        }
    }
    if into_callout
        && let Some(pi) = prev
        && in_callout(text, blocks, pi)
    {
        return "> ";
    }
    ""
}

/// Computes the target indentation for block `from` when moved to slot `to`.
fn target_indent_for_move<'a>(
    text: &'a str,
    blocks: &[Block],
    from: usize,
    to: usize,
    new_quote: &str,
) -> &'a str {
    if !new_quote.is_empty() {
        return "";
    }
    let moved = &blocks[from];
    let old_q = quote_prefix_of(text, moved).len();
    let old_indent = leading_ws(&text[moved.range.start + old_q..moved.range.end]);
    let prev = (0..to).rev().find(|&i| i != from).map(|i| &blocks[i]);
    let next = (to..blocks.len()).find(|&i| i != from).map(|i| &blocks[i]);

    if moved.kind == BlockKind::List {
        // If a nested list item is moved to a position with no list neighbor above it, flatten
        // its indent to top level; otherwise keep its own indent.
        if !old_indent.is_empty()
            && prev.is_none_or(|b| {
                b.kind != BlockKind::List && leading_ws(&text[b.range.clone()]).is_empty()
            })
        {
            return "";
        }
        return old_indent;
    }

    let next_indent = next
        .filter(|b| b.kind != BlockKind::List && quote_prefix_of(text, b).is_empty())
        .map_or("", |b| leading_ws(&text[b.range.clone()]));
    let prev_indent = prev
        .filter(|b| b.kind != BlockKind::List && quote_prefix_of(text, b).is_empty())
        .map_or("", |b| leading_ws(&text[b.range.clone()]));

    if !next_indent.is_empty() {
        next_indent
    } else if !prev_indent.is_empty()
        && (!old_indent.is_empty() || next.is_some_and(|b| b.kind == BlockKind::List))
    {
        prev_indent
    } else {
        ""
    }
}

/// Whether CommonMark requires a blank `>` line between `a` and `b` inside a callout so they do
/// not merge into one block.
fn needs_blank_in_callout(a: BlockKind, b: BlockKind) -> bool {
    matches!(
        (a, b),
        (BlockKind::Paragraph, BlockKind::Paragraph | BlockKind::Rule)
            | (BlockKind::List | BlockKind::Table, BlockKind::Paragraph)
    )
}

/// Whether CommonMark requires a blank line between two blocks that are not in the same callout
/// so they do not merge or lazy-continue.
fn needs_blank_outside(a: &Block, a_quoted: bool, b: &Block, b_quoted: bool) -> bool {
    if a_quoted && b_quoted {
        // Two adjacent blockquotes/callouts merge without a blank line.
        return true;
    }
    if a_quoted && !b_quoted && b.kind == BlockKind::Paragraph {
        // A plain paragraph right after a blockquote lazy-continues into it.
        return true;
    }
    matches!(
        (a.kind, b.kind),
        (BlockKind::Paragraph, BlockKind::Paragraph | BlockKind::Rule)
            | (BlockKind::List | BlockKind::Table, BlockKind::Paragraph)
    )
}

/// True when the document already separates top-level blocks with blank lines. Tight Live-mode
/// notes (single `\n` between blocks) return `false` so dragging never invents blank lines.
fn document_uses_blank_gaps(text: &str, blocks: &[Block]) -> bool {
    for pair in blocks.windows(2) {
        let a_q = !quote_prefix_of(text, &pair[0]).is_empty();
        let b_q = !quote_prefix_of(text, &pair[1]).is_empty();
        if a_q && b_q && !is_callout_header(text, &pair[1]) {
            continue;
        }
        if pair[0].kind == BlockKind::List && pair[1].kind == BlockKind::List {
            continue;
        }
        if text[pair[0].range.end..pair[1].range.start].contains('\n') {
            return true;
        }
    }
    false
}

/// Separator string to place between two adjacent blocks when reassembling after a move.
fn separator_between(
    text: &str,
    a: &Block,
    a_quoted: bool,
    b: &Block,
    b_quoted: bool,
    prefer_blank_outside: bool,
) -> &'static str {
    if a_quoted && b_quoted && !is_callout_header(text, b) {
        if is_callout_header(text, a) || !needs_blank_in_callout(a.kind, b.kind) {
            ""
        } else {
            ">\n"
        }
    } else if a.kind == BlockKind::List && b.kind == BlockKind::List {
        ""
    } else if prefer_blank_outside || needs_blank_outside(a, a_quoted, b, b_quoted) {
        "\n"
    } else {
        ""
    }
}

fn move_in(
    text: &str,
    blocks: &[Block],
    from: usize,
    to: usize,
    into_callout: bool,
) -> Option<FormatEdit> {
    let moving_callout = is_callout_header(text, blocks.get(from)?);
    let moving = if moving_callout {
        from..callout_group_end(text, blocks, from)
    } else {
        from..from + 1
    };
    let target_in_callout =
        !target_quote_for_move(text, blocks, &moving, to, into_callout).is_empty();
    move_in_explicit(text, blocks, from, to, target_in_callout)
}

fn move_in_explicit(
    text: &str,
    blocks: &[Block],
    from: usize,
    to: usize,
    target_in_callout: bool,
) -> Option<FormatEdit> {
    if blocks.get(from)?.kind == BlockKind::FrontMatter
        || to > blocks.len()
        || blocks
            .get(to)
            .is_some_and(|block| block.kind == BlockKind::FrontMatter)
    {
        return None;
    }

    let moving_callout = is_callout_header(text, &blocks[from]);
    let moving = if moving_callout {
        from..callout_group_end(text, blocks, from)
    } else {
        from..from + 1
    };

    let old_quote = quote_prefix_of(text, &blocks[from]);
    let new_quote = if target_in_callout { "> " } else { "" };
    // Disallow dragging a callout into another callout.
    if moving_callout && !new_quote.is_empty() {
        return None;
    }
    if to >= moving.start && to <= moving.end {
        let crossing_callout_edge = !moving_callout
            && ((to == moving.start && old_quote.is_empty() && !new_quote.is_empty())
                || (to == moving.end && !old_quote.is_empty() && new_quote.is_empty()));
        if !crossing_callout_edge {
            return None;
        }
    }

    let moving_card = !moving_callout && is_card_block(text, &blocks[from]);
    let prefer_blank_outside = !moving_card && document_uses_blank_gaps(text, blocks);
    let old_indent =
        leading_ws(&text[blocks[from].range.start + old_quote.len()..blocks[from].range.end]);
    let new_indent = if moving_callout {
        ""
    } else {
        target_indent_for_move(text, blocks, from, to, new_quote)
    };

    let first = moving.start.min(to);
    let end = moving.end.max(to);
    let mut order: Vec<usize> = (first..end).filter(|i| !moving.contains(i)).collect();
    let insert_at = if moving.start < to { order.len() } else { 0 };
    for (offset, idx) in moving.clone().enumerate() {
        order.insert(insert_at + offset, idx);
    }

    let is_quoted_after = |idx: usize| -> bool {
        if moving.contains(&idx) {
            if moving_callout {
                true
            } else {
                !new_quote.is_empty()
            }
        } else {
            !quote_prefix_of(text, &blocks[idx]).is_empty()
        }
    };

    let before = first.checked_sub(1).map(|index| &blocks[index]);
    let after = blocks.get(end);
    let start = before.map_or(blocks[first].range.start, |block| block.range.end);
    let limit = after.map_or(text.len(), |block| block.range.start);
    let mut replacement = String::new();
    if let Some(prev_blk) = before {
        let first_idx = order[0];
        if first_idx == first && !moving.contains(&first_idx) {
            replacement.push_str(&text[prev_blk.range.end..blocks[first_idx].range.start]);
        } else {
            let sep = separator_between(
                text,
                prev_blk,
                !quote_prefix_of(text, prev_blk).is_empty(),
                &blocks[first_idx],
                is_quoted_after(first_idx),
                prefer_blank_outside,
            );
            replacement.push_str(sep);
        }
    }
    let mut selection = start;
    for (position, index) in order.iter().copied().enumerate() {
        if position > 0 {
            let previous = order[position - 1];
            if previous + 1 == index && moving.contains(&previous) == moving.contains(&index) {
                replacement.push_str(&text[blocks[previous].range.end..blocks[index].range.start]);
            } else {
                let sep = separator_between(
                    text,
                    &blocks[previous],
                    is_quoted_after(previous),
                    &blocks[index],
                    is_quoted_after(index),
                    prefer_blank_outside,
                );
                replacement.push_str(sep);
            }
        }
        if index == moving.start {
            selection += replacement.len();
        }
        let body = text[blocks[index].range.clone()].trim_end_matches('\n');
        if !moving_callout && index == from && (old_quote != new_quote || old_indent != new_indent)
        {
            replacement.push_str(&requote_and_reindent(
                body, old_quote, old_indent, new_quote, new_indent,
            ));
        } else {
            replacement.push_str(body);
        }
        replacement.push('\n');
    }
    if let Some(next_blk) = after {
        let last_idx = *order.last().unwrap();
        if last_idx + 1 == end && !moving.contains(&last_idx) {
            replacement.push_str(&text[blocks[last_idx].range.end..next_blk.range.start]);
        } else {
            let sep = separator_between(
                text,
                &blocks[last_idx],
                is_quoted_after(last_idx),
                next_blk,
                !quote_prefix_of(text, next_blk).is_empty(),
                prefer_blank_outside,
            );
            replacement.push_str(sep);
        }
    }
    Some(edit(text, start..limit, replacement, selection))
}

/// Moves the caret's block above its previous neighbor.
pub fn move_block_up(text: &str, spans: &[Span], caret: usize) -> Option<FormatEdit> {
    let blocks = blocks(text, spans);
    let from = caret_block(text, &blocks, caret)?;
    move_in(text, &blocks, from, from.checked_sub(1)?, false)
}

/// Moves the caret's block below its next neighbor.
pub fn move_block_down(text: &str, spans: &[Span], caret: usize) -> Option<FormatEdit> {
    let blocks = blocks(text, spans);
    let from = caret_block(text, &blocks, caret)?;
    move_in(text, &blocks, from, from + 2, false)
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
    let end_idx = if is_callout_header(text, block) {
        callout_group_end(text, &blocks, index)
    } else {
        index + 1
    };
    let group_range = block.range.start..blocks[end_idx - 1].range.end;
    let source = &text[group_range.clone()];
    let start = group_range.end;
    let in_callout = !is_callout_header(text, block) && !quote_prefix_of(text, block).is_empty();
    let prefix = if in_callout {
        if source.ends_with('\n') {
            ">\n"
        } else {
            "\n>\n"
        }
    } else if source.ends_with('\n') {
        "\n"
    } else {
        "\n\n"
    };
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
    let callout_header = is_callout_header(text, block);
    let child_quote = if block.kind == BlockKind::Quote {
        ""
    } else {
        quote_prefix_of(text, block)
    };
    // Disallow converting a child block inside a callout into a nested callout.
    if !child_quote.is_empty() && target == TurnInto::Callout {
        return None;
    }
    let end_idx = if callout_header {
        callout_group_end(text, &blocks, index)
    } else {
        index + 1
    };
    let block_range = block.range.start..blocks[end_idx - 1].range.end;
    let raw = &text[block_range.clone()];
    let indent = leading_ws(&raw[child_quote.len()..]);
    let has_trailing_nl = raw.ends_with('\n');
    let body = raw.strip_suffix('\n').unwrap_or(raw);
    let dedented = if child_quote.is_empty() && indent.is_empty() {
        body.to_owned()
    } else {
        requote_and_reindent(body, child_quote, indent, "", "")
    };
    let inner_lines = strip_block_syntax(block.kind, &dedented);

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
    if !child_quote.is_empty() || !indent.is_empty() {
        converted = requote_and_reindent(&converted, "", "", child_quote, indent);
    }
    if has_trailing_nl {
        converted.push('\n');
    }
    if converted == raw {
        return None;
    }
    let caret = block_range.start + converted.trim_end_matches('\n').len();
    Some(edit(text, block_range, converted, caret))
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
    let end_idx = if is_callout_header(text, block) {
        callout_group_end(text, &blocks, index)
    } else {
        index + 1
    };
    let group_start = block.range.start;
    let previous = index.checked_sub(1).and_then(|i| blocks.get(i));
    if let (Some(previous), Some(next)) = (previous, blocks.get(end_idx)) {
        let sep = separator_between(
            text,
            previous,
            !quote_prefix_of(text, previous).is_empty(),
            next,
            !quote_prefix_of(text, next).is_empty(),
            document_uses_blank_gaps(text, &blocks),
        );
        return Some(edit(
            text,
            previous.range.end..next.range.start,
            sep.to_owned(),
            previous.range.end + sep.len(),
        ));
    }
    let (range, caret) = if let Some(next) = blocks.get(end_idx) {
        (group_start..next.range.start, group_start)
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
        let pieces = [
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
        let text = pieces.map(|(_, source)| source).join("\n");
        let expected = [
            (FrontMatter, "---\ntags: [test]\n---\n"),
            (Heading, "# Heading\n"),
            (Paragraph, "Two\nlines\n"),
            (CodeBlock, "```\na\n\nb\n```\n"),
            (Quote, "> A\n>\n> B\n"),
            (List, "- one\n"),
            (List, "  - child\n"),
            (List, "- two\n  continuation\n"),
            (Table, "| A |\n|---|\n| B |\n"),
            (Image, "![alt](local.png)\n"),
            (Rule, "***\n"),
            (Paragraph, "an inline ![alt](local.png) and text"),
        ];
        assert_eq!(split(&text), expected);
    }

    #[test]
    fn nested_blocks_inside_list_items_are_independent_and_reindent_on_move() {
        use BlockKind::*;
        let doc = "\
- Linux
- Windows

    ```c++
    void main()
    ```

    ```card
    url: https://example.com
    ```
";
        let spans = parse(doc);
        assert_eq!(
            split(doc),
            [
                (List, "- Linux\n"),
                (List, "- Windows\n"),
                (CodeBlock, "    ```c++\n    void main()\n    ```\n"),
                (
                    CodeBlock,
                    "    ```card\n    url: https://example.com\n    ```\n"
                ),
            ]
        );

        // Deleting the nested code block leaves `- Windows` and the sibling card intact.
        assert_eq!(
            apply(doc, delete_block(doc, &spans, 2)).0,
            "\
- Linux
- Windows

    ```card
    url: https://example.com
    ```
"
        );

        // Moving the nested code block to top level (above `- Linux`) strips its 4-space indent.
        assert_eq!(
            apply(doc, move_block(doc, &spans, 2, 0)).0,
            "\
```c++
void main()
```

- Linux
- Windows

    ```card
    url: https://example.com
    ```
"
        );

        // Reordering the nested code block below its sibling nested card keeps its 4-space indent.
        assert_eq!(
            apply(doc, move_block(doc, &spans, 2, 4)).0,
            "\
- Linux
- Windows

    ```card
    url: https://example.com
    ```

    ```c++
    void main()
    ```
"
        );

        // Reordering tight list items keeps them tight (no blank line inserted).
        let tight = "- a\n- b\n- c\n";
        assert_eq!(
            apply(tight, move_block(tight, &parse(tight), 0, 2)).0,
            "- b\n- a\n- c\n"
        );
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
        assert_eq!(apply_turn("- [x] one\n", TurnInto::Numbered), "1. one\n");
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

    #[test]
    fn drags_blocks_into_within_and_out_of_callouts_and_disallows_nested_callout() {
        let text = concat!(
            "Outside\n\n",
            "> [!tip] Title\n",
            "> First\n",
            ">\n",
            "> Second\n",
        );
        let spans = parse(text);
        let bs = blocks(text, &spans);
        // [Outside, CalloutHeader, First, Second]
        assert_eq!(bs.len(), 4);

        // Drag `Outside` (0) into the callout between header (1) and `First` (2) -> slot 2
        let (into, _) = apply(text, move_block(text, &spans, 0, 2));
        assert_eq!(into, "> [!tip] Title\n> Outside\n>\n> First\n>\n> Second\n");

        // Reorder `Second` (3) before `First` (2) inside the callout
        let (reordered, _) = apply(text, move_block(text, &spans, 3, 2));
        assert_eq!(
            reordered,
            "Outside\n\n> [!tip] Title\n> Second\n>\n> First\n"
        );

        // Drag `First` (2) out of the callout to the top (slot 0)
        let (out, _) = apply(text, move_block(text, &spans, 2, 0));
        assert_eq!(out, "First\n\nOutside\n\n> [!tip] Title\n> Second\n");

        // Dragging the callout header (1) moves the entire callout above `Outside` (slot 0)
        let (whole, _) = apply(text, move_block(text, &spans, 1, 0));
        assert_eq!(whole, "> [!tip] Title\n> First\n>\n> Second\n\nOutside\n");

        // Dragging one callout into another callout is refused
        let two = "> [!tip] A\n> a1\n\n> [!note] B\n> b1\n";
        let two_spans = parse(two);
        assert_eq!(move_block(two, &two_spans, 0, 3), None);
    }

    #[test]
    fn drags_into_end_of_callout_without_extra_blank_lines() {
        let text = concat!(
            "> [!tip]\n",
            "> para\n",
            "> ```rust\n",
            "> fn main() {}\n",
            "> ```\n",
            "\n",
            "## Next\n",
        );
        let spans = parse(text);
        // [Header(0), para(1), code(2), Next(3)]
        assert_eq!(blocks(text, &spans).len(), 4);

        // Drag code block (2) out above the callout (slot 0)
        let (out, _) = apply(text, move_block_into_callout(text, &spans, 2, 0, false));
        assert_eq!(
            out,
            "```rust\nfn main() {}\n```\n\n> [!tip]\n> para\n\n## Next\n"
        );

        // Drag code block (now 0) back into the END of the callout (slot 3, into_callout = true):
        // round-trips cleanly with zero extra blank lines!
        let out_spans = parse(&out);
        let (back, _) = apply(&out, move_block_into_callout(&out, &out_spans, 0, 3, true));
        assert_eq!(back, text);

        // Drag `## Next` (3) UP into the end of the callout (slot 3, into_callout = true)
        let (pulled_in, _) = apply(text, move_block_into_callout(text, &spans, 3, 3, true));
        assert_eq!(
            pulled_in,
            "> [!tip]\n> para\n> ```rust\n> fn main() {}\n> ```\n> ## Next\n"
        );

        // Reorder `para` (1) to be the last child of the callout (slot 3, into_callout = true)
        let (reordered, _) = apply(text, move_block_into_callout(text, &spans, 1, 3, true));
        assert_eq!(
            reordered,
            "> [!tip]\n> ```rust\n> fn main() {}\n> ```\n> para\n\n## Next\n"
        );

        // Eject last child `code` (2) right below the callout (slot 3, into_callout = false)
        let (ejected, _) = apply(text, move_block_into_callout(text, &spans, 2, 3, false));
        assert_eq!(
            ejected,
            "> [!tip]\n> para\n\n```rust\nfn main() {}\n```\n\n## Next\n"
        );

        // Drag into an empty (header-only) callout
        let empty_callout = "> [!tip]\n\nAfter\n";
        let empty_spans = parse(empty_callout);
        let (filled, _) = apply(
            empty_callout,
            move_block_to(
                empty_callout,
                &empty_spans,
                1,
                DropTarget::InsideCallout {
                    callout: 0,
                    before: 1,
                },
            ),
        );
        assert_eq!(filled, "> [!tip]\n> After\n");

        // Tight single-newline document: dragging out of a callout and back in adds ZERO blank lines!
        let tight = concat!(
            "```pwsh\n",
            "cargo run\n",
            "```\n",
            "> [!tip]\n",
            "> para\n",
            "> ```rust\n",
            "> fn main() {}\n",
            "> ```\n",
            "## Next\n",
        );
        let tight_spans = parse(tight);
        // [pwsh(0), Header(1), para(2), rust(3), Next(4)]
        let (tight_out, _) = apply(
            tight,
            move_block_to(tight, &tight_spans, 3, DropTarget::TopLevel { before: 1 }),
        );
        assert_eq!(
            tight_out,
            concat!(
                "```pwsh\n",
                "cargo run\n",
                "```\n",
                "```rust\n",
                "fn main() {}\n",
                "```\n",
                "> [!tip]\n",
                "> para\n",
                "## Next\n",
            )
        );
        let tight_out_spans = parse(&tight_out);
        // Drag `rust` (1) back into the END of the callout (callout=2, before=4)
        let (tight_back, _) = apply(
            &tight_out,
            move_block_to(
                &tight_out,
                &tight_out_spans,
                1,
                DropTarget::InsideCallout {
                    callout: 2,
                    before: 4,
                },
            ),
        );
        assert_eq!(tight_back, tight);
    }

    #[test]
    fn unindented_line_after_list_is_its_own_paragraph_block() {
        let text = "属性:\n- Schedules\n命令:\n";
        let spans = parse(text);
        let bs = blocks(text, &spans);
        assert_eq!(
            bs.iter()
                .map(|b| (b.kind, &text[b.range.clone()]))
                .collect::<Vec<_>>(),
            vec![
                (BlockKind::Paragraph, "属性:\n"),
                (BlockKind::List, "- Schedules\n"),
                (BlockKind::Paragraph, "命令:\n"),
            ]
        );
    }

    #[test]
    fn dragging_card_block_does_not_insert_blank_lines_above_or_below() {
        let text = concat!(
            "Para 1\n",
            "\n",
            "Para 2\n",
            "```card\n",
            "url: https://example.com\n",
            "```\n",
            "- item 1\n",
            "- item 2\n",
        );
        let spans = parse(text);
        // [Para 1(0), Para 2(1), card(2), item 1(3), item 2(4)]
        // Move card between Para 1 and Para 2 (slot 1): no extra blank lines above or below.
        let (between_paras, _) = apply(text, move_block(text, &spans, 2, 1));
        assert_eq!(
            between_paras,
            concat!(
                "Para 1\n",
                "```card\n",
                "url: https://example.com\n",
                "```\n",
                "Para 2\n",
                "- item 1\n",
                "- item 2\n",
            )
        );
        // Move card between tight list items (slot 4): no extra blank lines above or below.
        let (between_items, _) = apply(text, move_block(text, &spans, 2, 4));
        assert_eq!(
            between_items,
            concat!(
                "Para 1\n",
                "\n",
                "Para 2\n",
                "- item 1\n",
                "```card\n",
                "url: https://example.com\n",
                "```\n",
                "- item 2\n",
            )
        );
        // Move card to top (slot 0): no blank line below card, untouched gap stays intact.
        let (at_top, _) = apply(text, move_block(text, &spans, 2, 0));
        assert_eq!(
            at_top,
            concat!(
                "```card\n",
                "url: https://example.com\n",
                "```\n",
                "Para 1\n",
                "\n",
                "Para 2\n",
                "- item 1\n",
                "- item 2\n",
            )
        );
        // Move card out from between two paragraphs: paragraphs stay separated, no blank line
        // added above/below the card at its new location.
        let between_spans = parse(&between_paras);
        let (moved_below, _) = apply(
            &between_paras,
            move_block(&between_paras, &between_spans, 1, 5),
        );
        assert_eq!(
            moved_below,
            concat!(
                "Para 1\n",
                "\n",
                "Para 2\n",
                "- item 1\n",
                "- item 2\n",
                "```card\n",
                "url: https://example.com\n",
                "```\n",
            )
        );
    }
}
