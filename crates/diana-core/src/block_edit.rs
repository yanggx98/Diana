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
    /// Insert nested inside the list item at `list_item`, before block index `before`.
    InsideList { list_item: usize, before: usize },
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
        DropTarget::TopLevel { before } => {
            move_in_explicit(text, &blocks, from, before, false, None)
        }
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
            move_in_explicit(text, &blocks, from, before, true, None)
        }
        DropTarget::InsideList { list_item, before } => {
            let parent = blocks.get(list_item)?;
            if parent.kind != BlockKind::List
                || from == list_item
                || before <= list_item
                || before > blocks.len()
            {
                return None;
            }
            let moved = blocks.get(from)?;
            if moved.kind == BlockKind::FrontMatter || is_callout_header(text, moved) {
                return None;
            }
            let parent_in_callout = !quote_prefix_of(text, parent).is_empty();
            let indent = list_child_indent(text, &blocks, list_item, moved.kind == BlockKind::List);
            move_in_explicit(
                text,
                &blocks,
                from,
                before,
                parent_in_callout,
                Some(&indent),
            )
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

/// True when `block` is a fenced code block (including code, diagrams, math, and ` ```card `).
fn is_fenced_code_block(text: &str, block: &Block) -> bool {
    if block.kind != BlockKind::CodeBlock {
        return false;
    }
    let first = text[block.range.clone()].lines().next().unwrap_or("");
    let (q_len, _) = crate::markdown::quote_prefix(first);
    let trimmed = first[q_len..].trim_start();
    trimmed.starts_with("```") || trimmed.starts_with("~~~")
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

/// Whether CommonMark/GFM requires a blank `>` line between `a` and `b` inside a callout so they
/// do not merge into one block.
fn needs_blank_in_callout(text: &str, a: &Block, b: &Block) -> bool {
    match (a.kind, b.kind) {
        (BlockKind::Paragraph, BlockKind::Paragraph | BlockKind::Rule)
        | (BlockKind::Image, BlockKind::Rule)
        | (BlockKind::List | BlockKind::Table, BlockKind::Paragraph)
        | (BlockKind::Table, BlockKind::Table) => true,
        (BlockKind::Paragraph | BlockKind::Image, BlockKind::CodeBlock) => {
            !is_fenced_code_block(text, b)
        }
        _ => false,
    }
}

/// Whether CommonMark/GFM requires a blank line between two blocks that are not in the same
/// callout so they do not merge or lazy-continue.
fn needs_blank_outside(text: &str, a: &Block, a_quoted: bool, b: &Block, b_quoted: bool) -> bool {
    if a_quoted && b_quoted {
        // Two adjacent blockquotes/callouts merge without a blank line.
        return true;
    }
    if a_quoted && !b_quoted && matches!(b.kind, BlockKind::Paragraph | BlockKind::Image) {
        // A plain paragraph or standalone image right after a blockquote lazy-continues into it.
        return true;
    }
    match (a.kind, b.kind) {
        (BlockKind::Paragraph, BlockKind::Paragraph | BlockKind::Rule)
        | (BlockKind::Image, BlockKind::Rule)
        | (BlockKind::List | BlockKind::Table, BlockKind::Paragraph)
        | (BlockKind::Table, BlockKind::Table) => true,
        (BlockKind::Paragraph | BlockKind::Image, BlockKind::CodeBlock) => {
            !is_fenced_code_block(text, b)
        }
        _ => false,
    }
}

/// Separator string to place between two adjacent blocks when reassembling after a move or delete.
fn separator_between(
    text: &str,
    a: &Block,
    a_quoted: bool,
    b: &Block,
    b_quoted: bool,
    preserve_blank: bool,
) -> &'static str {
    if a_quoted && b_quoted && !is_callout_header(text, b) {
        if is_callout_header(text, a) || !needs_blank_in_callout(text, a, b) {
            ""
        } else {
            ">\n"
        }
    } else if a.kind == BlockKind::List && b.kind == BlockKind::List {
        ""
    } else if preserve_blank || needs_blank_outside(text, a, a_quoted, b, b_quoted) {
        "\n"
    } else {
        ""
    }
}

/// Computes the indentation string required for a block nested directly inside `blocks[list_item]`.
fn list_child_indent(
    text: &str,
    blocks: &[Block],
    list_item: usize,
    moving_is_list: bool,
) -> String {
    let parent = &blocks[list_item];
    let parent_q = quote_prefix_of(text, parent);
    let first_line = text[parent.range.clone()].lines().next().unwrap_or("");
    let after_q = &first_line[parent_q.len()..];
    let parent_ws = leading_ws(after_q);
    let parent_indent_cols = ws_cols(parent_ws);
    let rest = &after_q[parent_ws.len()..];
    let marker_cols = if rest.starts_with(['-', '*', '+']) {
        let spaces = rest[1..]
            .chars()
            .take_while(|c| matches!(c, ' ' | '\t'))
            .map(|c| if c == '\t' { 4 } else { 1 })
            .sum::<usize>();
        1 + spaces.max(1)
    } else {
        let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
        let after_d = &rest[digits..];
        let delim = usize::from(after_d.starts_with(['.', ')']));
        let spaces = after_d[delim..]
            .chars()
            .take_while(|c| matches!(c, ' ' | '\t'))
            .map(|c| if c == '\t' { 4 } else { 1 })
            .sum::<usize>();
        (digits + delim + spaces.max(1)).max(2)
    };
    let content_cols = parent_indent_cols + marker_cols;

    if !moving_is_list {
        // Reuse the indentation of an existing non-list sibling child under this list item when
        // present so sibling nested blocks stay visually aligned in source.
        for child in &blocks[list_item + 1..] {
            let child_q = quote_prefix_of(text, child);
            if child_q != parent_q {
                break;
            }
            let child_ws = leading_ws(&text[child.range.start + child_q.len()..child.range.end]);
            let child_cols = ws_cols(child_ws);
            if child_cols <= parent_indent_cols {
                break;
            }
            if child.kind != BlockKind::List && child_cols >= content_cols {
                return child_ws.to_owned();
            }
        }
        return " ".repeat(content_cols);
    }

    let unit = crate::markdown::indent_unit(text);
    " ".repeat((parent_indent_cols + unit).max(content_cols))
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
    move_in_explicit(text, blocks, from, to, target_in_callout, None)
}

fn move_in_explicit(
    text: &str,
    blocks: &[Block],
    from: usize,
    to: usize,
    target_in_callout: bool,
    explicit_indent: Option<&str>,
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

    let old_indent =
        leading_ws(&text[blocks[from].range.start + old_quote.len()..blocks[from].range.end]);
    let new_indent = if moving_callout {
        ""
    } else if let Some(indent) = explicit_indent {
        indent
    } else {
        target_indent_for_move(text, blocks, from, to, new_quote)
    };

    if to >= moving.start && to <= moving.end {
        let crossing_callout_edge = !moving_callout
            && ((to == moving.start && old_quote.is_empty() && !new_quote.is_empty())
                || (to == moving.end && !old_quote.is_empty() && new_quote.is_empty()));
        let changing_indent = !moving_callout && old_indent != new_indent;
        if !crossing_callout_edge && !changing_indent {
            return None;
        }
    }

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

    let source_had_blank = moving.start.checked_sub(1).is_some_and(|p| {
        text[blocks[p].range.end..blocks[moving.start].range.start].contains('\n')
    }) || blocks
        .get(moving.end)
        .is_some_and(|n| text[blocks[moving.end - 1].range.end..n.range.start].contains('\n'));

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
            // Never invent blank lines above a dropped block; only preserve an existing blank
            // line at the vacated gap where the moved block used to sit.
            let preserve_blank = !moving.contains(&first_idx) && source_had_blank;
            let sep = separator_between(
                text,
                prev_blk,
                !quote_prefix_of(text, prev_blk).is_empty(),
                &blocks[first_idx],
                is_quoted_after(first_idx),
                preserve_blank,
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
                let preserve_blank =
                    !moving.contains(&previous) && !moving.contains(&index) && source_had_blank;
                let sep = separator_between(
                    text,
                    &blocks[previous],
                    is_quoted_after(previous),
                    &blocks[index],
                    is_quoted_after(index),
                    preserve_blank,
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
        } else if !moving_callout
            && moving.contains(&last_idx)
            && !new_quote.is_empty()
            && end > 0
            && !quote_prefix_of(text, &blocks[end - 1]).is_empty()
            && quote_prefix_of(text, next_blk).is_empty()
        {
            // Appending inside the end of a callout keeps the callout's existing outer gap.
            replacement.push_str(&text[blocks[end - 1].range.end..next_blk.range.start]);
        } else {
            let preserve_blank = !moving.contains(&last_idx) && source_had_blank;
            let sep = separator_between(
                text,
                &blocks[last_idx],
                is_quoted_after(last_idx),
                next_blk,
                !quote_prefix_of(text, next_blk).is_empty(),
                preserve_blank,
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
        let had_blank = text[previous.range.end..block.range.start].contains('\n')
            || text[blocks[end_idx - 1].range.end..next.range.start].contains('\n');
        let sep = separator_between(
            text,
            previous,
            !quote_prefix_of(text, previous).is_empty(),
            next,
            !quote_prefix_of(text, next).is_empty(),
            had_blank,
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

        // Moving the nested code block to top level (above `- Linux`) strips its 4-space indent
        // without inventing an extra blank line below the fenced block.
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

        // Reordering the nested code block below its sibling nested card keeps its 4-space indent
        // without inventing an extra blank line between the fenced blocks.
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
            ("# Two\n\nthree\n\n\n# Four\none\n".into(), 22)
        );
        assert_eq!(
            apply(text, move_block(text, &spans, 3, 0)),
            ("# Four\none\n\n\n# Two\n\nthree\n".into(), 0)
        );
        assert_eq!(
            apply(text, move_block_down(text, &spans, 1)).0,
            "# Two\none\n\nthree\n\n\n# Four\n"
        );
        assert_eq!(
            apply(text, move_block_up(text, &spans, 8)).0,
            "# Two\none\n\nthree\n\n\n# Four\n"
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

        // Drag code block (2) out above the callout (slot 0): no extra blank line below the fence.
        let (out, _) = apply(text, move_block_into_callout(text, &spans, 2, 0, false));
        assert_eq!(
            out,
            "```rust\nfn main() {}\n```\n> [!tip]\n> para\n\n## Next\n"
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

        // Eject last child `code` (2) right below the callout (slot 3, into_callout = false):
        // no extra blank lines invented above or below the dropped block.
        let (ejected, _) = apply(text, move_block_into_callout(text, &spans, 2, 3, false));
        assert_eq!(
            ejected,
            "> [!tip]\n> para\n```rust\nfn main() {}\n```\n## Next\n"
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

    #[test]
    fn dragging_blocks_into_list_items_indents_them_as_children() {
        let text = concat!(
            "- Item 1\n",
            "- Item 2\n",
            "```rust\n",
            "fn main() {}\n",
            "```\n",
            "Note paragraph\n",
        );
        let spans = parse(text);
        // [Item 1(0), Item 2(1), rust(2), para(3)]
        // Drag fenced code block (2) into `- Item 1` (slot 1): indented by 2 spaces, no blank lines.
        let (code_in, _) = apply(
            text,
            move_block_to(
                text,
                &spans,
                2,
                DropTarget::InsideList {
                    list_item: 0,
                    before: 1,
                },
            ),
        );
        assert_eq!(
            code_in,
            concat!(
                "- Item 1\n",
                "  ```rust\n",
                "  fn main() {}\n",
                "  ```\n",
                "- Item 2\n",
                "\n",
                "Note paragraph\n",
            )
        );

        // Drag `- Item 2` (1) into `- Item 1` (0) as a nested sub-item.
        let (nested_list, _) = apply(
            text,
            move_block_to(
                text,
                &spans,
                1,
                DropTarget::InsideList {
                    list_item: 0,
                    before: 1,
                },
            ),
        );
        assert_eq!(
            nested_list,
            concat!(
                "- Item 1\n",
                "    - Item 2\n",
                "```rust\n",
                "fn main() {}\n",
                "```\n",
                "Note paragraph\n",
            )
        );

        // Drag paragraph (3) into `1. First` (ordered list requires 3-space child indent).
        let ordered = "1. First\n2. Second\n\nBody\n";
        let o_spans = parse(ordered);
        let (para_in, _) = apply(
            ordered,
            move_block_to(
                ordered,
                &o_spans,
                2,
                DropTarget::InsideList {
                    list_item: 0,
                    before: 1,
                },
            ),
        );
        assert_eq!(para_in, "1. First\n\n   Body\n2. Second\n");
        assert_eq!(
            split(&para_in),
            [
                (BlockKind::List, "1. First\n\n   Body\n"),
                (BlockKind::List, "2. Second\n"),
            ]
        );

        // Dragging an already-nested code block back to TopLevel strips its indentation in place.
        let code_in_spans = parse(&code_in);
        let (pulled_out, _) = apply(
            &code_in,
            move_block_to(
                &code_in,
                &code_in_spans,
                1,
                DropTarget::TopLevel { before: 1 },
            ),
        );
        assert_eq!(
            pulled_out,
            concat!(
                "- Item 1\n",
                "```rust\n",
                "fn main() {}\n",
                "```\n",
                "- Item 2\n",
                "\n",
                "Note paragraph\n",
            )
        );
    }

    #[test]
    fn adjacent_callouts_split_into_independent_blocks_and_stay_separate_on_move() {
        let text = "> [!tip] First\n> body 1\n> [!note] Second\n> body 2\n";
        let spans = parse(text);
        let bs = blocks(text, &spans);
        assert_eq!(
            bs.iter()
                .map(|b| (b.kind, &text[b.range.clone()]))
                .collect::<Vec<_>>(),
            vec![
                (BlockKind::Quote, "> [!tip] First\n"),
                (BlockKind::Paragraph, "> body 1\n"),
                (BlockKind::Quote, "> [!note] Second\n"),
                (BlockKind::Paragraph, "> body 2\n"),
            ]
        );
        // Dragging Second callout above First inserts a blank separator between them.
        let (swapped, _) = apply(text, move_block(text, &spans, 2, 0));
        assert_eq!(
            swapped,
            "> [!note] Second\n> body 2\n\n> [!tip] First\n> body 1\n"
        );
    }

    #[test]
    fn dragging_any_block_does_not_insert_extra_blank_lines() {
        // Document contains a blank line between Para 1 and Para 2; moving any block elsewhere
        // must not invent blank lines above or below the dropped block unless CommonMark requires
        // a separator to avoid merging blocks.
        let text = concat!(
            "Para 1\n",
            "\n",
            "Para 2\n",
            "## Heading\n",
            "- item 1\n",
            "- item 2\n",
            "| A | B |\n",
            "|---|---|\n",
            "| 1 | 2 |\n",
            "![pic](a.png)\n",
            "> [!note] Tip\n",
            "> body\n",
            "---\n",
        );
        let spans = parse(text);
        // [Para 1(0), Para 2(1), Heading(2), item 1(3), item 2(4), Table(5), Image(6),
        //  CalloutHeader(7), body(8), Rule(9)]

        // Drag Heading (2) between Para 1 and Para 2 (slot 1): zero blank lines above or below.
        let (moved_heading, _) = apply(text, move_block(text, &spans, 2, 1));
        assert_eq!(
            moved_heading,
            concat!(
                "Para 1\n",
                "## Heading\n",
                "Para 2\n",
                "- item 1\n",
                "- item 2\n",
                "| A | B |\n",
                "|---|---|\n",
                "| 1 | 2 |\n",
                "![pic](a.png)\n",
                "> [!note] Tip\n",
                "> body\n",
                "---\n",
            )
        );

        // Drag Table (5) between Heading (2) and item 1 (3): zero blank lines above or below.
        let (moved_table, _) = apply(text, move_block(text, &spans, 5, 3));
        assert_eq!(
            moved_table,
            concat!(
                "Para 1\n",
                "\n",
                "Para 2\n",
                "## Heading\n",
                "| A | B |\n",
                "|---|---|\n",
                "| 1 | 2 |\n",
                "- item 1\n",
                "- item 2\n",
                "![pic](a.png)\n",
                "> [!note] Tip\n",
                "> body\n",
                "---\n",
            )
        );

        // Drag Image (6) between Para 1 and Para 2 (slot 1): zero blank lines above or below.
        let (moved_image, _) = apply(text, move_block(text, &spans, 6, 1));
        assert_eq!(
            moved_image,
            concat!(
                "Para 1\n",
                "![pic](a.png)\n",
                "Para 2\n",
                "## Heading\n",
                "- item 1\n",
                "- item 2\n",
                "| A | B |\n",
                "|---|---|\n",
                "| 1 | 2 |\n",
                "> [!note] Tip\n",
                "> body\n",
                "---\n",
            )
        );

        // Drag Callout (7..=8) between Heading (2) and item 1 (3): zero blank lines above or
        // below the callout, while the vacated gap between Image and Rule gets a blank line so
        // `![pic](a.png)\n---` does not become a Setext heading.
        let (moved_callout, _) = apply(text, move_block(text, &spans, 7, 3));
        assert_eq!(
            moved_callout,
            concat!(
                "Para 1\n",
                "\n",
                "Para 2\n",
                "## Heading\n",
                "> [!note] Tip\n",
                "> body\n",
                "- item 1\n",
                "- item 2\n",
                "| A | B |\n",
                "|---|---|\n",
                "| 1 | 2 |\n",
                "![pic](a.png)\n",
                "\n",
                "---\n",
            )
        );

        // Drag Para 1 (0) between Heading (2) and item 1 (3): zero blank lines above or below.
        let (moved_para, _) = apply(text, move_block(text, &spans, 0, 3));
        assert_eq!(
            moved_para,
            concat!(
                "Para 2\n",
                "## Heading\n",
                "Para 1\n",
                "- item 1\n",
                "- item 2\n",
                "| A | B |\n",
                "|---|---|\n",
                "| 1 | 2 |\n",
                "![pic](a.png)\n",
                "> [!note] Tip\n",
                "> body\n",
                "---\n",
            )
        );

        // Drag Rule (9) between Heading (2) and item 1 (3): zero blank lines above or below.
        let (moved_rule, _) = apply(text, move_block(text, &spans, 9, 3));
        assert_eq!(
            moved_rule,
            concat!(
                "Para 1\n",
                "\n",
                "Para 2\n",
                "## Heading\n",
                "---\n",
                "- item 1\n",
                "- item 2\n",
                "| A | B |\n",
                "|---|---|\n",
                "| 1 | 2 |\n",
                "![pic](a.png)\n",
                "> [!note] Tip\n",
                "> body\n",
            )
        );

        // Drag Rule (9) directly below Para 1 (slot 1): requires blank line above so `Para 1\n---`
        // does not become a Setext heading, and zero blank lines below.
        let (rule_after_para, _) = apply(text, move_block(text, &spans, 9, 1));
        assert_eq!(
            rule_after_para,
            concat!(
                "Para 1\n",
                "\n",
                "---\n",
                "Para 2\n",
                "## Heading\n",
                "- item 1\n",
                "- item 2\n",
                "| A | B |\n",
                "|---|---|\n",
                "| 1 | 2 |\n",
                "![pic](a.png)\n",
                "> [!note] Tip\n",
                "> body\n",
            )
        );

        // Two adjacent tables stay separated by a blank line so GFM does not fuse them.
        let tables = "| A |\n|---|\n| 1 |\n## Mid\n| B |\n|---|\n| 2 |\n";
        let t_spans = parse(tables);
        let (adjacent_tables, _) = apply(tables, move_block(tables, &t_spans, 2, 1));
        assert_eq!(
            adjacent_tables,
            "| A |\n|---|\n| 1 |\n\n| B |\n|---|\n| 2 |\n## Mid\n"
        );
    }
}
