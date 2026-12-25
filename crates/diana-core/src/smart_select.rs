//! Progressive multi-level selection (expand / shrink selection) over Markdown documents.
//!
//! Pure UI-free logic: given the document text, parsed Markdown [`Span`]s, structural [`Block`]s,
//! the current [`Selection`], and the selectable document bounds, computes a strictly nested chain
//! of semantic ranges from the innermost unit (word) out to the whole document.

use std::ops::Range;

use unicode_segmentation::UnicodeSegmentation;

use crate::{
    Selection,
    block_edit::{Block, BlockKind},
    callout,
    markdown::{Span, SpanKind, quote_prefix},
    motion,
};

/// Semantic category of a progressive selection step.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SelectionLevelKind {
    Word,
    PairInner,
    PairOuter,
    InlineInner,
    InlineOuter,
    Sentence,
    TableCell,
    LineContent,
    Line,
    TableRow,
    BlockInner,
    Block,
    ListSubtree,
    List,
    Section(u8),
    Document,
}

impl SelectionLevelKind {
    fn priority(self) -> u8 {
        match self {
            Self::Word => 0,
            Self::PairInner => 1,
            Self::InlineInner => 2,
            Self::PairOuter => 3,
            Self::InlineOuter => 4,
            Self::TableCell => 5,
            Self::Sentence => 6,
            Self::LineContent => 7,
            Self::Line => 8,
            Self::TableRow => 9,
            Self::BlockInner => 10,
            Self::Block => 11,
            Self::ListSubtree => 12,
            Self::List => 13,
            Self::Section(level) => 14 + (6u8.saturating_sub(level)),
            Self::Document => 25,
        }
    }
}

/// One step in a progressive selection expansion chain.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SelectionLevel {
    pub kind: SelectionLevelKind,
    pub range: Range<usize>,
}

/// Computes the strictly expanding chain of structural selection levels that contain `selection`,
/// bounded to `doc_scope` (for example `visible_start..text.len()` in Live mode or `0..text.len()`
/// in Source mode).
///
/// When `live` is true, single-line selections inside a blockquote or callout header that would
/// start before the hidden `> ` / `> [!type] ` prefix are omitted (except for `doc_scope` itself),
/// matching Live mode's prefix clamping rules.
pub fn selection_chain(
    text: &str,
    spans: &[Span],
    blocks: &[Block],
    selection: Selection,
    doc_scope: Range<usize>,
    live: bool,
) -> Vec<SelectionLevel> {
    let scope_start = text.floor_char_boundary(doc_scope.start.min(text.len()));
    let scope_end = text
        .floor_char_boundary(doc_scope.end.min(text.len()))
        .max(scope_start);
    let scope = scope_start..scope_end;
    if scope.is_empty() {
        return Vec::new();
    }

    let raw_sel = selection.range();
    let sel_start = text
        .floor_char_boundary(raw_sel.start.clamp(scope.start, scope.end))
        .clamp(scope.start, scope.end);
    let sel_end = text
        .floor_char_boundary(raw_sel.end.clamp(scope.start, scope.end))
        .clamp(sel_start, scope.end);
    let sel = sel_start..sel_end;
    if sel == scope {
        return Vec::new();
    }

    let mut candidates: Vec<SelectionLevel> = Vec::new();
    let mut push = |kind: SelectionLevelKind, range: Range<usize>| {
        if range.start >= scope.start
            && range.end <= scope.end
            && range.start <= sel.start
            && sel.end <= range.end
            && range.len() > sel.len()
            && text.is_char_boundary(range.start)
            && text.is_char_boundary(range.end)
        {
            candidates.push(SelectionLevel { kind, range });
        }
    };

    let standalone_image = standalone_image_block(text, blocks, &sel);
    let in_code_block = enclosing_code_block(spans, &sel);
    let in_table_row = enclosing_table_row(spans, &sel);
    let in_front_matter = spans
        .iter()
        .any(|s| s.kind == SpanKind::FrontMatter && contains(&s.range, &sel));

    // 1. Word
    if standalone_image.is_none()
        && let Some(word) = word_candidate(text, &sel, &scope)
    {
        push(SelectionLevelKind::Word, word);
    }

    // 2. Paired brackets & quotes
    if standalone_image.is_none() {
        let pair_scope = if let Some(code_span) = in_code_block {
            code_body_range(text, code_span)
                .unwrap_or_else(|| trim_trailing_newlines(text, &code_span.range))
        } else if let Some(row_span) = in_table_row {
            row_span
                .cells
                .iter()
                .find(|c| contains(c, &sel))
                .cloned()
                .unwrap_or_else(|| motion::line_range(text, sel.start))
        } else {
            motion::line_range(text, sel.start)
        };
        if contains(&pair_scope, &sel) {
            let allow_multiline = in_code_block.is_some();
            for (kind, range) in pair_candidates(text, &pair_scope, &sel, spans, allow_multiline) {
                push(kind, range);
            }
        }
    }

    // 3. Markdown inline spans (inner content -> full span with syntax markers)
    if in_code_block.is_none() && !in_front_matter && standalone_image.is_none() {
        for span in spans {
            if !is_inline_span(span.kind) || !contains(&span.range, &sel) {
                continue;
            }
            if let Some(inner) = inline_inner_range(span)
                && contains(&inner, &sel)
            {
                push(SelectionLevelKind::InlineInner, inner);
            }
            push(SelectionLevelKind::InlineOuter, span.range.clone());
        }
    }

    // 4. Table cell & row
    if let Some(row_span) = in_table_row {
        for cell in &row_span.cells {
            if contains(cell, &sel) {
                push(SelectionLevelKind::TableCell, cell.clone());
            }
        }
        push(
            SelectionLevelKind::TableRow,
            trim_trailing_newlines(text, &row_span.range),
        );
    }

    // 5. Sentence (paragraphs, list item text, quote/callout text — skipped in code/table/heading/frontmatter)
    if standalone_image.is_none()
        && in_code_block.is_none()
        && in_table_row.is_none()
        && !in_front_matter
        && let Some(sent) = sentence_candidate(text, spans, blocks, &sel)
    {
        push(SelectionLevelKind::Sentence, sent);
    }

    // 6. Line content & full line (skipped for tables and standalone images)
    if standalone_image.is_none() && in_table_row.is_none() && !text[sel.clone()].contains('\n') {
        let line = motion::line_range(text, sel.start);
        let hidden_prefix = live
            .then(|| live_hidden_quote_content_start(text, spans, &line))
            .flatten();
        if let Some(content) = line_content_range(text, spans, &line, in_code_block.is_some())
            && contains(&content, &sel)
        {
            push(SelectionLevelKind::LineContent, content);
        }
        if hidden_prefix.is_none() {
            push(SelectionLevelKind::Line, line);
        }
    }

    // 7. Code block body & full code block
    if let Some(code_span) = in_code_block {
        if let Some(body) = code_body_range(text, code_span)
            && contains(&body, &sel)
        {
            push(SelectionLevelKind::BlockInner, body);
        }
        push(
            SelectionLevelKind::Block,
            trim_trailing_newlines(text, &code_span.range),
        );
    }

    // 8. Structural blocks (paragraph, heading, table, single list item, rule, image, front matter)
    for block in blocks {
        let range = trim_trailing_newlines(text, &block.range);
        if !contains(&range, &sel) {
            continue;
        }
        if live && is_clamped_single_line_quote(text, spans, &range) {
            continue;
        }
        push(SelectionLevelKind::Block, range);
    }

    // 9. Callout & BlockQuote containers (callout body -> full callout / nested quote -> full quote)
    for span in spans {
        if !matches!(span.kind, SpanKind::BlockQuote { .. }) {
            continue;
        }
        let full = trim_trailing_newlines(text, &span.range);
        if !contains(&full, &sel) {
            continue;
        }
        if span.callout.is_some()
            && let Some(body) = callout_body_range(text, &full)
            && contains(&body, &sel)
            && !(live && is_clamped_single_line_quote(text, spans, &body))
        {
            push(SelectionLevelKind::BlockInner, body);
        } else if span.callout.is_none() {
            // If nested inside `>> ` lines, offer the inner quote level before the outermost quote.
            for nested in nested_quote_ranges(text, &full, &sel) {
                if !(live && is_clamped_single_line_quote(text, spans, &nested)) {
                    push(SelectionLevelKind::BlockInner, nested);
                }
            }
        }
        if !(live && is_clamped_single_line_quote(text, spans, &full)) {
            push(SelectionLevelKind::Block, full);
        }
    }

    // 10. Nested list subtrees & contiguous list containers
    let mut item_spans: Vec<(u8, Range<usize>)> = spans
        .iter()
        .filter_map(|s| match s.kind {
            SpanKind::ListItem { depth, .. } => {
                Some((depth, trim_trailing_newlines(text, &s.range)))
            }
            _ => None,
        })
        .collect();
    item_spans.sort_by_key(|(_, r)| (r.start, std::cmp::Reverse(r.end)));

    for (_, range) in &item_spans {
        if contains(range, &sel) && !(live && is_clamped_single_line_quote(text, spans, range)) {
            push(SelectionLevelKind::ListSubtree, range.clone());
        }
    }
    for list_range in contiguous_list_ranges(text, &item_spans, &sel) {
        if !(live && is_clamped_single_line_quote(text, spans, &list_range)) {
            push(SelectionLevelKind::List, list_range);
        }
    }

    // 11. Heading sections (H6 -> ... -> H1)
    for (level, range) in section_ranges(text, spans, &scope) {
        if contains(&range, &sel) {
            push(SelectionLevelKind::Section(level), range);
        }
    }

    // 12. Document scope
    push(SelectionLevelKind::Document, scope.clone());

    // Sort smallest-first, breaking equal-length ties by semantic priority, and keep a strictly
    // nested chain where every step contains the previous one.
    candidates.sort_by_key(|c| (c.range.len(), c.kind.priority(), c.range.start));

    let mut chain: Vec<SelectionLevel> = Vec::new();
    let mut current = sel;
    for candidate in candidates {
        if candidate.range == current {
            continue;
        }
        if candidate.range.start <= current.start && current.end <= candidate.range.end {
            current = candidate.range.clone();
            chain.push(candidate);
        }
    }
    chain
}

/// Returns the next strictly larger selection level after `selection` within `doc_scope`, or
/// `None` when `selection` already covers `doc_scope`.
pub fn expand_selection(
    text: &str,
    spans: &[Span],
    blocks: &[Block],
    selection: Selection,
    doc_scope: Range<usize>,
    live: bool,
) -> Option<SelectionLevel> {
    selection_chain(text, spans, blocks, selection, doc_scope, live)
        .into_iter()
        .next()
}

fn contains(outer: &Range<usize>, inner: &Range<usize>) -> bool {
    outer.start <= inner.start && inner.end <= outer.end
}

fn trim_trailing_newlines(text: &str, range: &Range<usize>) -> Range<usize> {
    let slice = &text[range.clone()];
    let trimmed_len = slice.trim_end_matches(['\n', '\r']).len();
    range.start..range.start + trimmed_len
}

fn is_inline_span(kind: SpanKind) -> bool {
    matches!(
        kind,
        SpanKind::Strong
            | SpanKind::Emphasis
            | SpanKind::Strikethrough
            | SpanKind::Highlight
            | SpanKind::Code
            | SpanKind::Link
            | SpanKind::Image
            | SpanKind::Tag
    )
}

fn inline_inner_range(span: &Span) -> Option<Range<usize>> {
    if span.kind == SpanKind::Tag {
        let start = span.range.start + 1;
        return (start < span.range.end).then_some(start..span.range.end);
    }
    if span.markers.len() >= 2 {
        let start = span.markers[0].range.end;
        let end = span.markers[span.markers.len() - 1].range.start;
        if start < end {
            return Some(start..end);
        }
    }
    None
}

fn standalone_image_block<'a>(
    text: &str,
    blocks: &'a [Block],
    sel: &Range<usize>,
) -> Option<&'a Block> {
    blocks.iter().find(|b| {
        b.kind == BlockKind::Image && contains(&trim_trailing_newlines(text, &b.range), sel)
    })
}

fn enclosing_code_block<'a>(spans: &'a [Span], sel: &Range<usize>) -> Option<&'a Span> {
    spans
        .iter()
        .find(|s| s.kind == SpanKind::CodeBlock && contains(&s.range, sel))
}

fn enclosing_table_row<'a>(spans: &'a [Span], sel: &Range<usize>) -> Option<&'a Span> {
    spans
        .iter()
        .find(|s| matches!(s.kind, SpanKind::TableRow { .. }) && contains(&s.range, sel))
}

fn is_wordlike(s: &str) -> bool {
    s.chars().any(char::is_alphanumeric)
}

/// Word containing `sel`. When `sel` is an empty caret right at the end of a word (before
/// whitespace, punctuation, or line end), prefers that word over the following gap.
fn word_candidate(text: &str, sel: &Range<usize>, scope: &Range<usize>) -> Option<Range<usize>> {
    if text[sel.clone()].contains('\n') {
        return None;
    }
    let line = motion::line_range(text, sel.start);
    let line_start = line.start.max(scope.start);
    let line_end = line.end.min(scope.end);
    if line_start >= line_end || sel.end > line_end {
        return None;
    }
    let slice = &text[line_start..line_end];

    if sel.is_empty() {
        let rel = sel.start - line_start;
        let mut prev_word: Option<Range<usize>> = None;
        for (i, seg) in slice.split_word_bound_indices() {
            let r = i..i + seg.len();
            if rel < r.end {
                if is_wordlike(seg) {
                    return Some(line_start + r.start..line_start + r.end);
                }
                if let Some(prev) = prev_word
                    && prev.end == rel
                {
                    return Some(line_start + prev.start..line_start + prev.end);
                }
                return (!seg.trim().is_empty())
                    .then_some(line_start + r.start..line_start + r.end);
            }
            if is_wordlike(seg) {
                prev_word = Some(r);
            } else {
                prev_word = None;
            }
        }
        // Caret at end of line: prefer the immediately preceding word.
        if let Some(prev) = prev_word
            && prev.end == rel
        {
            return Some(line_start + prev.start..line_start + prev.end);
        }
        return None;
    }

    // Non-empty selection: if it lies strictly inside a single word segment, expand to that word.
    let rel_start = sel.start - line_start;
    let rel_end = sel.end - line_start;
    for (i, seg) in slice.split_word_bound_indices() {
        let r = i..i + seg.len();
        if r.start <= rel_start && rel_end <= r.end && r.len() > (rel_end - rel_start) {
            return Some(line_start + r.start..line_start + r.end);
        }
    }
    None
}

fn open_to_close_bracket(ch: char) -> Option<char> {
    match ch {
        '(' => Some(')'),
        '[' => Some(']'),
        '{' => Some('}'),
        '（' => Some('）'),
        '【' => Some('】'),
        '「' => Some('」'),
        '『' => Some('』'),
        '《' => Some('》'),
        '〈' => Some('〉'),
        '“' => Some('”'),
        '‘' => Some('’'),
        _ => None,
    }
}

fn is_close_bracket(ch: char) -> bool {
    matches!(
        ch,
        ')' | ']' | '}' | '）' | '】' | '」' | '』' | '》' | '〉' | '”' | '’'
    )
}

fn is_link_label_brackets(spans: &[Span], open_start: usize, close_end: usize) -> bool {
    spans.iter().any(|s| {
        matches!(s.kind, SpanKind::Link | SpanKind::Image)
            && s.markers.len() >= 2
            && s.markers[0].range.end == open_start + 1
            && s.markers[1].range.start + 1 == close_end
    })
}

fn is_escaped(bytes: &[u8], rel: usize) -> bool {
    let mut slashes = 0usize;
    let mut i = rel;
    while i > 0 && bytes[i - 1] == b'\\' {
        slashes += 1;
        i -= 1;
    }
    slashes % 2 == 1
}

/// Finds paired bracket and quote ranges enclosing `sel` inside `scope`.
fn pair_candidates(
    text: &str,
    scope: &Range<usize>,
    sel: &Range<usize>,
    spans: &[Span],
    allow_multiline: bool,
) -> Vec<(SelectionLevelKind, Range<usize>)> {
    let slice = &text[scope.clone()];
    let bytes = slice.as_bytes();
    let mut out = Vec::new();

    // 1. Asymmetric brackets & CJK smart quotes (stack-matched, supports nesting).
    let mut stack: Vec<(char, usize, usize)> = Vec::new(); // (expected_close, open_start, open_end)
    for (rel, ch) in slice.char_indices() {
        if ch == '\n' && !allow_multiline {
            stack.clear();
            continue;
        }
        if is_escaped(bytes, rel) {
            continue;
        }
        if let Some(close) = open_to_close_bracket(ch) {
            stack.push((close, scope.start + rel, scope.start + rel + ch.len_utf8()));
        } else if is_close_bracket(ch)
            && let Some(pos) = stack.iter().rposition(|&(expected, _, _)| expected == ch)
        {
            let (_, open_start, open_end) = stack[pos];
            stack.truncate(pos);
            let close_start = scope.start + rel;
            let close_end = close_start + ch.len_utf8();
            if !allow_multiline && is_link_label_brackets(spans, open_start, close_end) {
                continue;
            }
            let inner = open_end..close_start;
            let outer = open_start..close_end;
            if contains(&outer, sel) {
                if !inner.is_empty() && contains(&inner, sel) {
                    out.push((SelectionLevelKind::PairInner, inner));
                }
                out.push((SelectionLevelKind::PairOuter, outer));
            }
        }
    }

    // 2. Symmetric ASCII quotes (`"` and `'`) on the single line holding `sel`.
    if !text[sel.clone()].contains('\n') {
        let line = motion::line_range(text, sel.start);
        let q_start = line.start.max(scope.start);
        let q_end = line.end.min(scope.end);
        if q_start < q_end {
            let line_slice = &text[q_start..q_end];
            let line_bytes = line_slice.as_bytes();
            for quote in ['"', '\''] {
                let mut open: Option<usize> = None;
                let chars: Vec<(usize, char)> = line_slice.char_indices().collect();
                for (idx, &(rel, ch)) in chars.iter().enumerate() {
                    if ch != quote || is_escaped(line_bytes, rel) {
                        continue;
                    }
                    // Skip apostrophes inside words like `don't` or `it's`.
                    if quote == '\'' {
                        let prev_alnum = idx > 0 && chars[idx - 1].1.is_ascii_alphanumeric();
                        let next_alnum =
                            idx + 1 < chars.len() && chars[idx + 1].1.is_ascii_alphanumeric();
                        if prev_alnum && next_alnum {
                            continue;
                        }
                    }
                    if let Some(open_rel) = open.take() {
                        let abs_open = q_start + open_rel;
                        let abs_close = q_start + rel;
                        let inner = (abs_open + 1)..abs_close;
                        let outer = abs_open..(abs_close + 1);
                        if contains(&outer, sel) {
                            if !inner.is_empty() && contains(&inner, sel) {
                                out.push((SelectionLevelKind::PairInner, inner));
                            }
                            out.push((SelectionLevelKind::PairOuter, outer));
                        }
                    } else {
                        open = Some(rel);
                    }
                }
            }
        }
    }

    out
}

/// Computes the visible content range of a single line (stripping heading `#`, list/task markers,
/// quote/callout prefixes, or code indentation).
fn line_content_range(
    text: &str,
    spans: &[Span],
    line: &Range<usize>,
    in_code_block: bool,
) -> Option<Range<usize>> {
    if line.is_empty() {
        return None;
    }
    let slice = &text[line.clone()];
    if in_code_block {
        let trimmed_start = slice.len() - slice.trim_start_matches([' ', '\t']).len();
        let trimmed_end = slice.trim_end_matches([' ', '\t']).len();
        let start = line.start + trimmed_start;
        let end = line.start + trimmed_end;
        return (start < end).then_some(start..end);
    }

    // Callout header line: `> [!tip] Title` -> `Title`.
    if let Some(title) = callout::title_range(slice)
        && spans
            .iter()
            .any(|s| s.range.start == line.start && s.callout.is_some())
    {
        let start = line.start + title.start;
        return (start < line.end).then_some(start..line.end);
    }

    // ATX heading line: `### Heading` -> `Heading`.
    if let Some(h) = spans
        .iter()
        .find(|s| matches!(s.kind, SpanKind::Heading(_)) && contains(&s.range, line))
    {
        let start = h
            .markers
            .first()
            .map_or(h.range.start, |m| m.range.end)
            .max(line.start);
        let end = h
            .markers
            .get(1)
            .map_or(h.range.end, |m| m.range.start)
            .min(line.end);
        let end = start + text[start..end].trim_end_matches([' ', '\t']).len();
        return (start < end).then_some(start..end);
    }

    // Strip leading quote prefix(es) `> `, then optional list marker (`- `, `1. `) and task `[ ] `.
    let (q_len, _) = quote_prefix(slice);
    let mut start = line.start + q_len;

    if let Some(item) = spans.iter().find(|s| {
        matches!(s.kind, SpanKind::ListItem { .. })
            && s.range.start == line.start
            && !s.markers.is_empty()
    }) {
        start = start.max(item.markers[0].range.end);
        if let Some(task) = spans.iter().find(|s| {
            matches!(s.kind, SpanKind::Task { .. })
                && s.range.start >= start
                && s.range.end <= line.end
        }) {
            start = task.range.end;
            while start < line.end && matches!(text.as_bytes()[start], b' ' | b'\t') {
                start += 1;
            }
        }
    } else {
        // Trim leading indentation whitespace on continuation / quoted / indented lines.
        while start < line.end && matches!(text.as_bytes()[start], b' ' | b'\t') {
            start += 1;
        }
    }

    let mut end = line.end;
    while end > start && matches!(text.as_bytes()[end - 1], b' ' | b'\t') {
        end -= 1;
    }
    (start < end).then_some(start..end)
}

/// If `line` is a Live-mode callout header or blockquote line whose prefix is hidden (and
/// `Editor::clamp_callout_selection` keeps single-line selections starting at or after
/// `content_start`), returns `Some(content_start)`.
fn live_hidden_quote_content_start(
    text: &str,
    spans: &[Span],
    line: &Range<usize>,
) -> Option<usize> {
    let slice = &text[line.clone()];
    if let Some(title) = callout::title_range(slice)
        && spans
            .iter()
            .any(|s| s.range.start == line.start && s.callout.is_some())
    {
        return Some(line.start + title.start);
    }
    spans
        .iter()
        .filter(|s| {
            matches!(s.kind, SpanKind::BlockQuote { .. })
                && s.range.start <= line.end
                && line.start <= s.range.end
        })
        .flat_map(|s| s.markers.iter())
        .find_map(|m| {
            (m.range.start >= line.start && m.range.end <= line.end).then_some(m.range.end)
        })
}

/// True when `range` lies on a single line that has a hidden Live-mode quote/callout prefix and
/// starts before that prefix ends, meaning `clamp_callout_selection` would shrink it back.
fn is_clamped_single_line_quote(text: &str, spans: &[Span], range: &Range<usize>) -> bool {
    if text[range.clone()].contains('\n') {
        return false;
    }
    let line = motion::line_range(text, range.start);
    live_hidden_quote_content_start(text, spans, &line)
        .is_some_and(|content_start| range.start < content_start)
}

/// Finds the sentence containing `sel` inside the current prose block (paragraph, list item text,
/// or quote/callout body paragraph). Skips headings, rules, tables, code blocks, and front matter.
fn sentence_candidate(
    text: &str,
    spans: &[Span],
    blocks: &[Block],
    sel: &Range<usize>,
) -> Option<Range<usize>> {
    let block = blocks.iter().find(|b| {
        matches!(
            b.kind,
            BlockKind::Paragraph | BlockKind::List | BlockKind::Quote
        ) && contains(&trim_trailing_newlines(text, &b.range), sel)
    })?;
    let block_range = trim_trailing_newlines(text, &block.range);

    // Do not treat a callout header line as a sentence container.
    if block.kind == BlockKind::Quote
        && !text[block_range.clone()].contains('\n')
        && callout::title_range(&text[block_range.clone()]).is_some()
    {
        return None;
    }

    // Compute the prose range to scan for sentences.
    // For multi-line blockquotes (which carry `> ` prefixes on every line), restrict sentence
    // splitting to the current line's visible content so a "sentence" never starts mid-line
    // after `> ` and swallows raw `> ` / `>> ` prefixes on later lines.
    let prose_range = if block.kind == BlockKind::Quote {
        if text[sel.clone()].contains('\n') {
            return None;
        }
        let line = motion::line_range(text, sel.start);
        let content = line_content_range(text, spans, &line, false)?;
        if !contains(&content, sel) {
            return None;
        }
        content
    } else {
        let first_line = motion::line_range(text, block_range.start);
        let prose_start = line_content_range(text, spans, &first_line, false)
            .map_or(block_range.start, |r| r.start)
            .clamp(block_range.start, block_range.end);
        if sel.start < prose_start {
            return None;
        }
        prose_start..block_range.end
    };

    // Ranges where punctuation must not split sentences (inline code, links, images).
    let protected: Vec<Range<usize>> = spans
        .iter()
        .filter(|s| {
            matches!(s.kind, SpanKind::Code | SpanKind::Link | SpanKind::Image)
                && s.range.start < prose_range.end
                && s.range.end > prose_range.start
        })
        .map(|s| s.range.clone())
        .collect();
    let in_protected = |abs: usize| protected.iter().any(|r| r.start <= abs && abs < r.end);

    let slice = &text[prose_range.clone()];
    let chars: Vec<(usize, char)> = slice.char_indices().collect();
    let mut sentences: Vec<Range<usize>> = Vec::new();
    let mut seg_start = prose_range.start;

    let mut i = 0;
    while i < chars.len() {
        let (rel, ch) = chars[i];
        let abs = prose_range.start + rel;
        if in_protected(abs) {
            i += 1;
            continue;
        }

        let is_cjk_end = matches!(ch, '。' | '！' | '？');
        let is_ascii_end = matches!(ch, '.' | '!' | '?') && {
            let next = chars.get(i + 1).map(|&(_, c)| c);
            match next {
                None => true,
                Some(c) if c.is_whitespace() => true,
                Some(c) if is_sentence_trailer(c) => chars
                    .get(i + 2)
                    .map(|&(_, c2)| c2)
                    .is_none_or(char::is_whitespace),
                _ => false,
            }
        };

        if is_cjk_end || is_ascii_end {
            // Absorb consecutive terminators (`?!`, `...`, `！！`) and immediately following
            // closing quotes/brackets (`”`, `」`, `)`, `"`).
            let mut j = i + 1;
            while j < chars.len() && matches!(chars[j].1, '。' | '！' | '？' | '.' | '!' | '?') {
                j += 1;
            }
            while j < chars.len() && is_sentence_trailer(chars[j].1) {
                j += 1;
            }
            let seg_end = if j < chars.len() {
                prose_range.start + chars[j].0
            } else {
                prose_range.end
            };
            if let Some(trimmed) = trim_prose_bounds(text, seg_start..seg_end) {
                sentences.push(trimmed);
            }
            seg_start = seg_end;
            i = j;
            continue;
        }
        i += 1;
    }

    if seg_start < prose_range.end
        && let Some(trimmed) = trim_prose_bounds(text, seg_start..prose_range.end)
    {
        sentences.push(trimmed);
    }

    // Only treat as a sentence step if we actually have a sentence containing `sel`.
    if let Some(found) = sentences.into_iter().find(|s| contains(s, sel)) {
        return Some(found);
    }
    None
}

fn is_sentence_trailer(ch: char) -> bool {
    matches!(
        ch,
        '”' | '’' | '」' | '』' | '）' | '】' | '》' | '"' | '\'' | ')'
    )
}

fn trim_prose_bounds(text: &str, range: Range<usize>) -> Option<Range<usize>> {
    let slice = &text[range.clone()];
    let lead = slice.len() - slice.trim_start().len();
    let trimmed = slice[lead..].trim_end();
    if trimmed.is_empty() {
        return None;
    }
    let start = range.start + lead;
    let end = start + trimmed.len();
    Some(start..end)
}

/// Inner body of a closed fenced code block (between the opening and closing fence lines).
fn code_body_range(text: &str, span: &Span) -> Option<Range<usize>> {
    if span.kind != SpanKind::CodeBlock || span.markers.len() < 2 {
        return None;
    }
    let open = &span.markers[0].range;
    let close = &span.markers[span.markers.len() - 1].range;
    let open_end = motion::line_range(text, open.start).end;
    let body_start = (open_end + 1).min(text.len());
    // Closing fence line starts right after the body's trailing newline.
    let close_line_start = motion::line_range(text, close.start).start;
    if close_line_start <= body_start {
        return None;
    }
    let body_end = if text.as_bytes().get(close_line_start - 1) == Some(&b'\n') {
        close_line_start - 1
    } else {
        close_line_start
    };
    (body_start < body_end).then_some(body_start..body_end)
}

/// Body of a callout (all lines after the `> [!type]` header line).
fn callout_body_range(text: &str, full: &Range<usize>) -> Option<Range<usize>> {
    let first_end = motion::line_range(text, full.start).end;
    let body_start = first_end + 1;
    if body_start >= full.end {
        return None;
    }
    let trimmed = trim_trailing_newlines(text, &(body_start..full.end));
    (!trimmed.is_empty()).then_some(trimmed)
}

/// For nested blockquotes (`>> ...` inside `> ...`), returns the contiguous run of lines at
/// intermediate quote depths strictly deeper than the outermost level.
fn nested_quote_ranges(text: &str, full: &Range<usize>, sel: &Range<usize>) -> Vec<Range<usize>> {
    let mut lines: Vec<(Range<usize>, usize)> = Vec::new();
    let mut pos = full.start;
    while pos <= full.end {
        let lr = motion::line_range(text, pos);
        let end = lr.end.min(full.end);
        let (_, depth) = quote_prefix(&text[lr.start..end]);
        lines.push((lr.start..end, depth));
        if end >= full.end {
            break;
        }
        pos = end + 1;
    }
    let min_depth = lines.iter().map(|&(_, d)| d).min().unwrap_or(0);
    let sel_min_depth = lines
        .iter()
        .filter(|(r, _)| r.end >= sel.start && r.start <= sel.end)
        .map(|&(_, d)| d)
        .min()
        .unwrap_or(min_depth);

    let mut out = Vec::new();
    for target_depth in (min_depth + 1..=sel_min_depth).rev() {
        let Some(first_idx) = lines.iter().position(|(r, _)| r.end >= sel.start) else {
            break;
        };
        let Some(last_idx) = lines.iter().rposition(|(r, _)| r.start <= sel.end) else {
            break;
        };
        if !lines[first_idx..=last_idx]
            .iter()
            .all(|&(_, d)| d >= target_depth)
        {
            continue;
        }
        let mut lo = first_idx;
        while lo > 0 && lines[lo - 1].1 >= target_depth {
            lo -= 1;
        }
        let mut hi = last_idx;
        while hi + 1 < lines.len() && lines[hi + 1].1 >= target_depth {
            hi += 1;
        }
        let range = lines[lo].0.start..lines[hi].0.end;
        if range != *full && contains(&range, sel) {
            out.push(range);
        }
    }
    out
}

/// Computes contiguous sibling list runs (both nested sub-lists and top-level lists) that contain
/// `sel`.
fn contiguous_list_ranges(
    text: &str,
    items: &[(u8, Range<usize>)],
    sel: &Range<usize>,
) -> Vec<Range<usize>> {
    let mut out = Vec::new();
    let max_depth = items
        .iter()
        .filter(|(_, r)| contains(r, sel))
        .map(|&(d, _)| d)
        .max();
    let Some(max_depth) = max_depth else {
        return out;
    };

    for depth in 0..=max_depth {
        let same_depth: Vec<&Range<usize>> = items
            .iter()
            .filter(|&&(d, _)| d == depth)
            .map(|(_, r)| r)
            .collect();
        let Some(hit) = same_depth.iter().position(|r| contains(r, sel)) else {
            continue;
        };
        // Parent item (if nested) bounds how far siblings can merge.
        let parent_bound = if depth > 0 {
            items
                .iter()
                .find(|&&(d, ref r)| d == depth - 1 && contains(r, same_depth[hit]))
                .map(|(_, r)| r.clone())
        } else {
            None
        };

        let mut lo = hit;
        while lo > 0
            && parent_bound
                .as_ref()
                .is_none_or(|p| contains(p, same_depth[lo - 1]))
            && gap_is_blank_or_quote(text, same_depth[lo - 1].end..same_depth[lo].start)
        {
            lo -= 1;
        }
        let mut hi = hit;
        while hi + 1 < same_depth.len()
            && parent_bound
                .as_ref()
                .is_none_or(|p| contains(p, same_depth[hi + 1]))
            && gap_is_blank_or_quote(text, same_depth[hi].end..same_depth[hi + 1].start)
        {
            hi += 1;
        }
        if hi > lo {
            out.push(same_depth[lo].start..same_depth[hi].end);
        }
    }
    out
}

fn gap_is_blank_or_quote(text: &str, gap: Range<usize>) -> bool {
    if gap.start >= gap.end {
        return true;
    }
    text[gap].lines().all(|l| {
        let (q_len, _) = quote_prefix(l);
        l[q_len..].trim().is_empty()
    })
}

/// Top-level ATX heading sections (`Heading(1..=6)` plus all content until the next heading of
/// equal or higher rank, trimming trailing blank separator lines).
fn section_ranges(text: &str, spans: &[Span], scope: &Range<usize>) -> Vec<(u8, Range<usize>)> {
    let headings: Vec<(u8, usize)> = spans
        .iter()
        .filter_map(|s| match s.kind {
            SpanKind::Heading(level) => {
                let line = motion::line_range(text, s.range.start);
                let (q_len, _) = quote_prefix(&text[line.clone()]);
                (q_len == 0 && line.start >= scope.start && line.start < scope.end)
                    .then_some((level, line.start))
            }
            _ => None,
        })
        .collect();

    let mut out = Vec::with_capacity(headings.len());
    for (i, &(level, start)) in headings.iter().enumerate() {
        let raw_end = headings[i + 1..]
            .iter()
            .find(|&&(next_level, _)| next_level <= level)
            .map_or(scope.end, |&(_, next_start)| next_start);
        // Trim trailing blank lines before the next heading (or EOF).
        let mut end = raw_end.min(scope.end);
        while end > start {
            let trimmed = text[start..end].trim_end_matches(['\n', '\r']);
            let last_line_start = trimmed.rfind('\n').map_or(0, |p| p + 1);
            if trimmed[last_line_start..].trim().is_empty() && last_line_start > 0 {
                end = start + last_line_start;
            } else {
                end = start + trimmed.len();
                break;
            }
        }
        if end > start {
            out.push((level, start..end));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{block_edit, markdown};

    fn chain_slices(text: &str, caret: usize, live: bool) -> Vec<(SelectionLevelKind, &str)> {
        let spans = markdown::parse(text);
        let blocks = block_edit::blocks(text, &spans);
        let scope_start = if live {
            markdown::frontmatter_len(text).unwrap_or(0)
        } else {
            0
        };
        selection_chain(
            text,
            &spans,
            &blocks,
            Selection::caret(caret),
            scope_start..text.len(),
            live,
        )
        .into_iter()
        .map(|lvl| (lvl.kind, &text[lvl.range]))
        .collect()
    }

    #[test]
    fn inline_markdown_two_step_and_sentence() {
        let text =
            "今天看了**[Diana 设计文档](https://example.com)**，感觉很不错。明天继续写代码。";
        let caret = text.find("Diana").unwrap() + 2;
        let steps = chain_slices(text, caret, true);
        let slices: Vec<&str> = steps.iter().map(|(_, s)| *s).collect();
        assert_eq!(
            slices,
            vec![
                "Diana",
                "Diana 设计文档",
                "[Diana 设计文档](https://example.com)",
                "**[Diana 设计文档](https://example.com)**",
                "今天看了**[Diana 设计文档](https://example.com)**，感觉很不错。",
                text,
            ]
        );
        assert_eq!(steps[0].0, SelectionLevelKind::Word);
        assert_eq!(steps[1].0, SelectionLevelKind::InlineInner);
        // `[Diana 设计文档](...)` is simultaneously the outer range of Link and the inner range of Strong.
        assert_eq!(steps[2].0, SelectionLevelKind::InlineInner);
        assert_eq!(steps[3].0, SelectionLevelKind::InlineOuter);
        assert_eq!(steps[4].0, SelectionLevelKind::Sentence);
    }

    #[test]
    fn standalone_image_selects_block_directly() {
        let text = "# Pics\n\n![diagram](assets/a.png)\n\nAfter\n";
        let caret = text.find("![").unwrap();
        let slices: Vec<&str> = chain_slices(text, caret, true)
            .into_iter()
            .map(|(_, s)| s)
            .collect();
        assert_eq!(
            slices,
            vec![
                "![diagram](assets/a.png)",
                "# Pics\n\n![diagram](assets/a.png)\n\nAfter",
                text,
            ]
        );
    }

    #[test]
    fn nested_blockquote_and_tag_two_step() {
        let text = "> outer\n>> inner #rust/async note\n>> second inner\n> tail\n";
        let caret = text.find("rust").unwrap() + 1;
        let slices: Vec<&str> = chain_slices(text, caret, false)
            .into_iter()
            .map(|(_, s)| s)
            .collect();
        assert_eq!(
            slices,
            vec![
                "rust",
                "rust/async",
                "#rust/async",
                "inner #rust/async note",
                ">> inner #rust/async note",
                ">> inner #rust/async note\n>> second inner",
                "> outer\n>> inner #rust/async note\n>> second inner\n> tail",
                text,
            ]
        );
    }

    #[test]
    fn non_empty_selection_expands_monotonically_and_stops_at_scope() {
        let text = "alpha **beta gamma** delta";
        let spans = markdown::parse(text);
        let blocks = block_edit::blocks(text, &spans);
        let start = text.find("beta").unwrap();
        let end = start + "beta g".len();
        let chain = selection_chain(
            text,
            &spans,
            &blocks,
            Selection {
                anchor: start,
                head: end,
            },
            0..text.len(),
            true,
        );
        let slices: Vec<&str> = chain.iter().map(|l| &text[l.range.clone()]).collect();
        assert_eq!(slices, vec!["beta gamma", "**beta gamma**", text]);
        assert!(
            expand_selection(
                text,
                &spans,
                &blocks,
                Selection {
                    anchor: 0,
                    head: text.len()
                },
                0..text.len(),
                true
            )
            .is_none()
        );
    }

    #[test]
    fn cjk_and_ascii_paired_brackets_and_quotes() {
        let text = "外层（中层「内层 “hello” 词」）结尾。";
        let caret = text.find("hello").unwrap() + 1;
        let slices: Vec<&str> = chain_slices(text, caret, true)
            .into_iter()
            .map(|(_, s)| s)
            .collect();
        assert_eq!(
            slices,
            vec![
                "hello",
                "“hello”",
                "内层 “hello” 词",
                "「内层 “hello” 词」",
                "中层「内层 “hello” 词」",
                "（中层「内层 “hello” 词」）",
                text,
            ]
        );
    }

    #[test]
    fn apostrophe_does_not_open_quote_pair() {
        let text = "It's a 'quoted phrase' here.";
        let caret = text.find("quoted").unwrap() + 1;
        let slices: Vec<&str> = chain_slices(text, caret, true)
            .into_iter()
            .map(|(_, s)| s)
            .collect();
        assert_eq!(
            slices,
            vec!["quoted", "quoted phrase", "'quoted phrase'", text]
        );
    }

    #[test]
    fn word_at_trailing_edge_prefers_left_word() {
        let text = "hello world";
        let caret = 5; // right after `hello`, before space
        let steps = chain_slices(text, caret, true);
        assert_eq!(steps[0], (SelectionLevelKind::Word, "hello"));
    }

    #[test]
    fn table_cell_row_table_document() {
        let text = "# Intro\n\n| Name | Value |\n| --- | --- |\n| **foo** | bar |\n\nTail\n";
        let caret = text.find("foo").unwrap() + 1;
        let steps = chain_slices(text, caret, true);
        let slices: Vec<&str> = steps.iter().map(|(_, s)| *s).collect();
        assert_eq!(
            slices,
            vec![
                "foo",
                "**foo**",
                "| **foo** | bar |",
                "| Name | Value |\n| --- | --- |\n| **foo** | bar |",
                "# Intro\n\n| Name | Value |\n| --- | --- |\n| **foo** | bar |\n\nTail",
                text,
            ]
        );
        assert_eq!(steps[2].0, SelectionLevelKind::TableRow);
        assert_eq!(steps[3].0, SelectionLevelKind::Block);
        assert_eq!(steps[4].0, SelectionLevelKind::Section(1));
    }

    #[test]
    fn table_cell_with_multiple_words_selects_cell_before_row() {
        let text = "| Col A | Col B |\n| --- | --- |\n| hello world | ok |\n";
        let caret = text.find("hello").unwrap() + 2;
        let steps = chain_slices(text, caret, true);
        let slices: Vec<&str> = steps.iter().map(|(_, s)| *s).collect();
        assert_eq!(
            slices,
            vec![
                "hello",
                "hello world",
                "| hello world | ok |",
                "| Col A | Col B |\n| --- | --- |\n| hello world | ok |",
                text,
            ]
        );
        assert_eq!(steps[1].0, SelectionLevelKind::TableCell);
        assert_eq!(steps[2].0, SelectionLevelKind::TableRow);
    }

    #[test]
    fn code_block_body_then_fenced_block() {
        let text = "Intro\n\n```rust\nfn main() {\n    let x = (1 + 2);\n}\n```\n\nAfter\n";
        let caret = text.find("1 + 2").unwrap();
        let steps = chain_slices(text, caret, true);
        let slices: Vec<&str> = steps.iter().map(|(_, s)| *s).collect();
        assert_eq!(
            slices,
            vec![
                "1",
                "1 + 2",
                "(1 + 2)",
                "let x = (1 + 2);",
                "    let x = (1 + 2);",
                "\n    let x = (1 + 2);\n",
                "{\n    let x = (1 + 2);\n}",
                "fn main() {\n    let x = (1 + 2);\n}",
                "```rust\nfn main() {\n    let x = (1 + 2);\n}\n```",
                text,
            ]
        );
        assert!(
            steps
                .iter()
                .any(|(k, s)| *k == SelectionLevelKind::BlockInner
                    && *s == "fn main() {\n    let x = (1 + 2);\n}")
        );
        assert!(
            steps
                .iter()
                .any(|(k, s)| *k == SelectionLevelKind::Block && s.starts_with("```rust"))
        );
    }

    #[test]
    fn nested_list_hierarchy() {
        let text = "- parent\n  - child one\n  - child two\n- sibling\n";
        let caret = text.find("one").unwrap() + 1;
        let steps = chain_slices(text, caret, true);
        let slices: Vec<&str> = steps.iter().map(|(_, s)| *s).collect();
        assert_eq!(
            slices,
            vec![
                "one",
                "child one",
                "  - child one",
                "  - child one\n  - child two",
                "- parent\n  - child one\n  - child two",
                "- parent\n  - child one\n  - child two\n- sibling",
                text,
            ]
        );
    }

    #[test]
    fn heading_sections_expand_upward() {
        let text = "# H1\n\n## H2\n\n### H3\n\nAlpha beta.\n\n### H3b\n\nGamma.\n\n# Next\n";
        let caret = text.find("Alpha").unwrap() + 1;
        let steps = chain_slices(text, caret, true);
        let slices: Vec<&str> = steps.iter().map(|(_, s)| *s).collect();
        assert_eq!(
            slices,
            vec![
                "Alpha",
                "Alpha beta.",
                "### H3\n\nAlpha beta.",
                "## H2\n\n### H3\n\nAlpha beta.\n\n### H3b\n\nGamma.",
                "# H1\n\n## H2\n\n### H3\n\nAlpha beta.\n\n### H3b\n\nGamma.",
                text,
            ]
        );
        assert_eq!(steps[2].0, SelectionLevelKind::Section(3));
        assert_eq!(steps[3].0, SelectionLevelKind::Section(2));
        assert_eq!(steps[4].0, SelectionLevelKind::Section(1));
    }

    #[test]
    fn callout_live_mode_respects_hidden_prefixes() {
        let text = "> [!tip] Custom Title\n> First body line\n> Second body line\n\nOutside\n";
        let caret = text.find("Title").unwrap() + 1;
        let steps = chain_slices(text, caret, true);
        let slices: Vec<&str> = steps.iter().map(|(_, s)| *s).collect();
        // Should NOT emit raw `> [!tip] Custom Title` on a single line in Live mode (clamped).
        assert_eq!(
            slices,
            vec![
                "Title",
                "Custom Title",
                "> [!tip] Custom Title\n> First body line\n> Second body line",
                text,
            ]
        );
    }

    #[test]
    fn live_mode_excludes_hidden_frontmatter_while_source_includes_it() {
        let text = "---\ntitle: Demo\n---\nHello world\n";
        let caret = text.find("Hello").unwrap() + 1;
        let live_steps = chain_slices(text, caret, true);
        assert_eq!(live_steps.last().unwrap().1, "Hello world\n");

        let source_steps = chain_slices(text, caret, false);
        assert_eq!(source_steps.last().unwrap().1, text);
    }

    #[test]
    fn decimals_and_urls_do_not_split_sentences() {
        let text = "Version 0.13.1 is on [site](https://a.b.com) now. Next line.";
        let caret = text.find("Version").unwrap() + 1;
        let slices: Vec<&str> = chain_slices(text, caret, true)
            .into_iter()
            .map(|(_, s)| s)
            .collect();
        assert_eq!(
            slices,
            vec![
                "Version",
                "Version 0.13.1 is on [site](https://a.b.com) now.",
                text,
            ]
        );
    }
}
