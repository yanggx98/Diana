//! Markdown spans for live rendering: where the elements are and which bytes are markers.

use std::{cmp::Reverse, ops::Range};

use pulldown_cmark::{CodeBlockKind, Event, Options, Parser, Tag, TagEnd};

use crate::highlight::Token;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SpanKind {
    /// An ATX heading of level 1 to 6.
    Heading(u8),
    Strong,
    Emphasis,
    Strikethrough,
    Highlight,
    Code,
    Link,
    CodeBlock,
    FrontMatter,
    Task {
        checked: bool,
    },
    /// A list item; `depth` is the nesting level, 0 at the top.
    ListItem {
        ordered: bool,
        depth: u8,
    },
    /// A block quote (the outermost one when they nest); `depth` is the deepest nesting in it.
    BlockQuote {
        depth: u8,
    },
    /// A horizontal rule (`---`, `***`, `___`).
    Rule,
    /// One row of a table, its cells in `Span::cells`.
    TableRow {
        header: bool,
    },
    /// The `|---|:-:|` row under the header.
    TableDelimiter,
    Image,
    /// An inline `#tag` (see the `tags` module), `#` included.
    Tag,
}

/// Horizontal alignment of a table column.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Align {
    Left,
    Center,
    Right,
}

/// Source bytes of an element that live rendering hides, or shows as `replacement` instead.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Marker {
    pub range: Range<usize>,
    pub replacement: Option<&'static str>,
}

/// One element of the note.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Span {
    pub kind: SpanKind,
    /// The whole element, markers included (the reveal rule uses it).
    pub range: Range<usize>,
    pub markers: Vec<Marker>,
    /// The cells of a table row (empty for everything else): the text of each cell without the
    /// pipes and the spaces around it.
    pub cells: Vec<Range<usize>>,
    /// The highlighted ranges of a fenced code block's code (sorted, absolute offsets); empty
    /// for everything else and for blocks without a known language.
    pub tokens: Vec<(Range<usize>, Token)>,
    /// Parsed callout header when this `BlockQuote` starts with `> [!type] ...`.
    pub callout: Option<crate::callout::CalloutHeader>,
}

impl Span {
    fn new(kind: SpanKind, range: Range<usize>, markers: Vec<Marker>) -> Span {
        Span {
            kind,
            range,
            markers,
            cells: Vec::new(),
            tokens: Vec::new(),
            callout: None,
        }
    }

    fn shifted(mut self, by: usize) -> Span {
        let shift = |r: &Range<usize>| r.start + by..r.end + by;
        self.range = shift(&self.range);
        for m in &mut self.markers {
            m.range = shift(&m.range);
        }
        for c in &mut self.cells {
            *c = shift(c);
        }
        for (r, _) in &mut self.tokens {
            *r = shift(r);
        }
        self
    }
}

/// Length in bytes of the frontmatter block at the start of `text`, including its closing
/// line and that line's newline; `None` when the text does not start with one.
pub fn frontmatter_len(text: &str) -> Option<usize> {
    let mut lines = text.split_inclusive('\n');
    let first = lines.next()?;
    if first.trim_end() != "---" {
        return None;
    }
    let mut len = first.len();
    for line in lines {
        len += line.len();
        let trimmed = line.trim_end();
        if trimmed == "---" || trimmed == "..." {
            return Some(len);
        }
    }
    None
}

/// A container whose children are being read.
struct Open {
    kind: Option<SpanKind>,
    range: Range<usize>,
    first_child: Option<usize>,
    last_child: usize,
    /// For a code block: whether it is fenced.
    fenced: bool,
    /// For a fenced code block: the language written after the opening fence.
    language: Option<String>,
    /// For the outermost block quote: the deepest nesting seen.
    max_quote: usize,
    /// For a table row: the cells read so far.
    cells: Vec<Range<usize>>,
    is_cell: bool,
}

impl Open {
    fn new(range: Range<usize>) -> Open {
        Open {
            kind: None,
            range,
            first_child: None,
            last_child: 0,
            fenced: false,
            language: None,
            max_quote: 0,
            cells: Vec::new(),
            is_cell: false,
        }
    }
}

fn touch(stack: &mut [Open], range: &Range<usize>) {
    if let Some(top) = stack.last_mut() {
        top.first_child = Some(top.first_child.map_or(range.start, |f| f.min(range.start)));
        top.last_child = top.last_child.max(range.end);
    }
}

fn marker(range: Range<usize>) -> Marker {
    Marker {
        range,
        replacement: None,
    }
}

/// Whether every byte of `text[range]` is one of `chars` (and the range is not empty).
fn only(text: &str, range: &Range<usize>, chars: &[char]) -> bool {
    range.start < range.end
        && text
            .get(range.clone())
            .is_some_and(|s| s.chars().all(|c| chars.contains(&c)))
}

/// Start of the line holding `pos`.
fn line_start(text: &str, pos: usize) -> usize {
    text[..pos.min(text.len())].rfind('\n').map_or(0, |i| i + 1)
}

/// End of the line holding `pos`, without its newline.
fn line_end(text: &str, pos: usize) -> usize {
    let pos = pos.min(text.len());
    text[pos..].find('\n').map_or(text.len(), |i| pos + i)
}

/// `range` without trailing newlines.
fn trim_newlines(text: &str, range: &Range<usize>) -> Range<usize> {
    let slice = &text[range.clone()];
    range.start..range.start + slice.trim_end_matches(['\n', '\r']).len()
}

/// `range` without the spaces and tabs around it.
fn trim_blanks(text: &str, range: &Range<usize>) -> Range<usize> {
    let slice = &text[range.clone()];
    let slice_end = slice.trim_end_matches([' ', '\t', '\n', '\r']);
    let start = range.start + (slice_end.len() - slice_end.trim_start_matches([' ', '\t']).len());
    let end = range.start + slice_end.len();
    if start >= end {
        range.start..range.start
    } else {
        start..end
    }
}

/// The spans of `text`, sorted by start (outer elements first at the same start).
///
/// A code fence that is never closed is not a code block here: CommonMark would make everything
/// after it code, which turns the rest of the note into a code block as soon as the opening
/// fence is typed. Such a fence is read as plain text, and the text after it as Markdown, until
/// the closing fence is written.
pub fn parse(text: &str) -> Vec<Span> {
    let mut spans = parse_once(text);
    let mut masked: Option<String> = None;
    // each round hides one unclosed fence; the ones after it may only show up then
    for _ in 0..16 {
        let Some(open) = spans
            .iter()
            .find(|s| s.kind == SpanKind::CodeBlock && s.markers.len() == 1)
        else {
            break;
        };
        let source = masked.as_deref().unwrap_or(text);
        let line = &source[open.markers[0].range.clone()];
        let Some(at) = line.find(['`', '~']) else {
            break;
        };
        let fence = line.as_bytes()[at];
        let run = line.as_bytes()[at..]
            .iter()
            .take_while(|b| **b == fence)
            .count();
        let start = open.markers[0].range.start + at;
        // same length, so every offset stays valid
        let next = format!(
            "{}{}{}",
            &source[..start],
            "x".repeat(run),
            &source[start + run..]
        );
        spans = parse_once(&next);
        masked = Some(next);
    }
    let source = masked.as_deref().unwrap_or(text);
    recover_interrupting_tables(source, &mut spans);
    // `#tag`s and `==highlight==`s are found from the other spans (not in code, links or the
    // front matter)
    let tags = crate::tags::inline_tag_ranges(text, &spans);
    let highlights = inline_highlight_spans(text, &spans);
    let cjk_emphasis = cjk_emphasis_spans(text, &spans);
    if !tags.is_empty() || !highlights.is_empty() || !cjk_emphasis.is_empty() {
        spans.extend(
            tags.into_iter()
                .map(|range| Span::new(SpanKind::Tag, range, Vec::new())),
        );
        spans.extend(highlights);
        spans.extend(cjk_emphasis);
        spans.sort_by_key(|s| (s.range.start, Reverse(s.range.end)));
    }
    spans
}

fn is_cjk_or_smart_punct(c: char) -> bool {
    matches!(
        c,
        '\u{2018}'
            | '\u{2019}'
            | '\u{201C}'
            | '\u{201D}'
            | '\u{2013}'
            | '\u{2014}'
            | '\u{2026}'
            | '\u{00B7}'
            | '\u{3000}'..='\u{303F}'
            | '\u{FF00}'..='\u{FF60}'
            | '\u{FFE0}'..='\u{FFE6}'
    )
}

fn is_cjk_context_char(c: char) -> bool {
    crate::outline::is_cjk(c) || is_cjk_or_smart_punct(c)
}

fn is_opening_punct(c: char) -> bool {
    matches!(
        c,
        '“' | '‘'
            | '「'
            | '『'
            | '【'
            | '（'
            | '《'
            | '〈'
            | '〔'
            | '〖'
            | '('
            | '['
            | '{'
            | '"'
            | '\''
    )
}

fn is_closing_punct(c: char) -> bool {
    matches!(
        c,
        '”' | '’'
            | '」'
            | '』'
            | '】'
            | '）'
            | '》'
            | '〉'
            | '〕'
            | '〗'
            | ')'
            | ']'
            | '}'
            | '"'
            | '\''
    )
}

/// Finds `**strong**`, `*emphasis*`, and `***both***` spans that strict CommonMark leaves
/// unpaired around CJK characters and smart/fullwidth punctuation (for example,
/// `说**“重点”**，`). Existing parsed markers, code, front matter, images, link URLs,
/// HTML comments, and escaped `\*` are skipped.
fn cjk_emphasis_spans(text: &str, spans: &[Span]) -> Vec<Span> {
    if !text.contains('*') {
        return Vec::new();
    }
    let mut skipped: Vec<Range<usize>> = Vec::new();
    let mut blocks: Vec<Range<usize>> = Vec::new();
    for s in spans {
        match s.kind {
            SpanKind::CodeBlock
            | SpanKind::FrontMatter
            | SpanKind::TableDelimiter
            | SpanKind::Rule => {
                skipped.push(s.range.clone());
                blocks.push(s.range.clone());
            }
            SpanKind::Code | SpanKind::Image => {
                skipped.push(s.range.clone());
            }
            SpanKind::Link
            | SpanKind::Heading(_)
            | SpanKind::ListItem { .. }
            | SpanKind::BlockQuote { .. }
            | SpanKind::Task { .. }
            | SpanKind::Strong
            | SpanKind::Emphasis
            | SpanKind::Strikethrough
            | SpanKind::Highlight => {
                for m in &s.markers {
                    skipped.push(m.range.clone());
                }
            }
            _ => {}
        }
    }
    let mut scan = 0;
    while let Some(rel) = text[scan..].find("<!--") {
        let start = scan + rel;
        if let Some(end_rel) = text[start + 4..].find("-->") {
            let end = start + 4 + end_rel + 3;
            skipped.push(start..end);
            scan = end;
        } else {
            break;
        }
    }
    let in_ranges = |ranges: &[Range<usize>], pos: usize| -> Option<usize> {
        ranges
            .iter()
            .filter(|r| r.start <= pos && pos < r.end)
            .map(|r| r.end)
            .max()
    };

    let bytes = text.as_bytes();
    let len = bytes.len();
    let mut out = Vec::new();
    let mut open_strong: Option<(usize, bool)> = None;
    let mut open_em: Option<(usize, bool)> = None;
    let mut i = 0;
    while i < len {
        if let Some(end) = in_ranges(&blocks, i) {
            open_strong = None;
            open_em = None;
            i = end;
            continue;
        }
        if let Some(end) = in_ranges(&skipped, i) {
            i = end;
            continue;
        }
        if bytes[i] == b'\n' {
            let mut j = i + 1;
            while j < len && matches!(bytes[j], b' ' | b'\t' | b'\r') {
                j += 1;
            }
            if j < len && bytes[j] == b'\n' {
                open_strong = None;
                open_em = None;
            }
            i += 1;
            continue;
        }
        if bytes[i] == b'|' {
            if spans.iter().any(|s| {
                matches!(s.kind, SpanKind::TableRow { .. }) && s.range.start <= i && i < s.range.end
            }) {
                open_strong = None;
                open_em = None;
            }
            i += 1;
            continue;
        }
        if bytes[i] == b'*' {
            let run_start = i;
            while i < len && bytes[i] == b'*' && in_ranges(&skipped, i).is_none() {
                i += 1;
            }
            let run_end = i;
            let run_len = run_end - run_start;
            if !(1..=3).contains(&run_len) {
                continue;
            }
            let mut bs = 0;
            let mut k = run_start;
            while k > 0 && bytes[k - 1] == b'\\' {
                bs += 1;
                k -= 1;
            }
            if bs % 2 == 1 {
                continue;
            }
            let prev = text[..run_start].chars().next_back();
            let next = text[run_end..].chars().next();
            let prev_is_ws = prev.is_none_or(char::is_whitespace);
            let next_is_ws = next.is_none_or(char::is_whitespace);
            let prev_cjk = prev.is_some_and(is_cjk_context_char);
            let next_cjk = next.is_some_and(is_cjk_context_char);
            let touches_cjk = prev_cjk || next_cjk;
            let can_open = !next_is_ws
                && next.is_some_and(|c| !is_closing_punct(c) || crate::outline::is_cjk(c))
                && (prev_is_ws || prev_cjk || next_cjk || next.is_some_and(is_opening_punct));
            let can_close = !prev_is_ws
                && prev.is_some_and(|c| !is_opening_punct(c) || crate::outline::is_cjk(c))
                && (next_is_ws || prev_cjk || next_cjk || prev.is_some_and(is_closing_punct));

            let emit_pair =
                |out: &mut Vec<Span>, kind: SpanKind, open: usize, close: usize, w: usize| {
                    out.push(Span::new(
                        kind,
                        open..close + w,
                        vec![
                            Marker {
                                range: open..open + w,
                                replacement: None,
                            },
                            Marker {
                                range: close..close + w,
                                replacement: None,
                            },
                        ],
                    ));
                };

            match run_len {
                2 => {
                    if let Some((open_start, open_cjk)) = open_strong
                        && can_close
                        && (open_cjk || touches_cjk)
                        && open_start + 2 < run_start
                    {
                        emit_pair(&mut out, SpanKind::Strong, open_start, run_start, 2);
                        open_strong = None;
                        continue;
                    }
                    if can_open && open_strong.is_none() {
                        open_strong = Some((run_start, touches_cjk));
                    }
                }
                1 => {
                    if let Some((open_start, open_cjk)) = open_em
                        && can_close
                        && (open_cjk || touches_cjk)
                        && open_start + 1 < run_start
                    {
                        emit_pair(&mut out, SpanKind::Emphasis, open_start, run_start, 1);
                        open_em = None;
                        continue;
                    }
                    if can_open && open_em.is_none() {
                        open_em = Some((run_start, touches_cjk));
                    }
                }
                3 => {
                    let mut pos = run_start;
                    let mut rem = 3usize;
                    if can_close {
                        // Close in LIFO order so nested `***...***` stays balanced.
                        while rem > 0 {
                            let s_open = open_strong.filter(|(o, cjk)| {
                                rem >= 2 && (*cjk || touches_cjk) && o + 2 < pos
                            });
                            let e_open = open_em.filter(|(o, cjk)| {
                                rem >= 1 && (*cjk || touches_cjk) && o + 1 < pos
                            });
                            match (s_open, e_open) {
                                (Some((so, _)), Some((eo, _))) if eo > so => {
                                    emit_pair(&mut out, SpanKind::Emphasis, eo, pos, 1);
                                    open_em = None;
                                    pos += 1;
                                    rem -= 1;
                                }
                                (Some((so, _)), _) => {
                                    emit_pair(&mut out, SpanKind::Strong, so, pos, 2);
                                    open_strong = None;
                                    pos += 2;
                                    rem -= 2;
                                }
                                (None, Some((eo, _))) => {
                                    emit_pair(&mut out, SpanKind::Emphasis, eo, pos, 1);
                                    open_em = None;
                                    pos += 1;
                                    rem -= 1;
                                }
                                (None, None) => break,
                            }
                        }
                    }
                    if can_open && rem > 0 {
                        if rem >= 2 && open_strong.is_none() {
                            open_strong = Some((pos, touches_cjk));
                            pos += 2;
                            rem -= 2;
                        }
                        if rem >= 1 && open_em.is_none() {
                            open_em = Some((pos, touches_cjk));
                        }
                    }
                }
                _ => {}
            }
            continue;
        }
        i += 1;
    }
    out
}

/// Finds `==highlight==` spans in `text`, skipping code, front matter, image/link syntax,
/// HTML comments, escaped `\==`, runs of 3+ `=`, inner whitespace (`== a ==`), and paragraph
/// breaks.
fn inline_highlight_spans(text: &str, spans: &[Span]) -> Vec<Span> {
    if !text.contains("==") {
        return Vec::new();
    }
    // Ranges where `==` cannot open or close a highlight.
    let mut skipped: Vec<Range<usize>> = Vec::new();
    // Block boundaries that also cancel any currently open `==`.
    let mut blocks: Vec<Range<usize>> = Vec::new();
    for s in spans {
        match s.kind {
            SpanKind::CodeBlock
            | SpanKind::FrontMatter
            | SpanKind::TableDelimiter
            | SpanKind::Rule => {
                skipped.push(s.range.clone());
                blocks.push(s.range.clone());
            }
            SpanKind::Code | SpanKind::Image => {
                skipped.push(s.range.clone());
            }
            SpanKind::Link => {
                for m in &s.markers {
                    skipped.push(m.range.clone());
                }
            }
            _ => {}
        }
    }
    // Exclude HTML comments (`<!-- ... -->`).
    let mut scan = 0;
    while let Some(rel) = text[scan..].find("<!--") {
        let start = scan + rel;
        if let Some(end_rel) = text[start + 4..].find("-->") {
            let end = start + 4 + end_rel + 3;
            skipped.push(start..end);
            scan = end;
        } else {
            break;
        }
    }
    let in_ranges = |ranges: &[Range<usize>], pos: usize| -> Option<usize> {
        ranges
            .iter()
            .filter(|r| r.start <= pos && pos < r.end)
            .map(|r| r.end)
            .max()
    };

    let bytes = text.as_bytes();
    let len = bytes.len();
    let mut out = Vec::new();
    let mut open: Option<usize> = None;
    let mut i = 0;
    while i < len {
        if let Some(end) = in_ranges(&blocks, i) {
            open = None;
            i = end;
            continue;
        }
        if let Some(end) = in_ranges(&skipped, i) {
            i = end;
            continue;
        }
        if bytes[i] == b'\n' {
            // Blank line (paragraph break) cancels any unclosed highlight.
            let mut j = i + 1;
            while j < len && matches!(bytes[j], b' ' | b'\t' | b'\r') {
                j += 1;
            }
            if j < len && bytes[j] == b'\n' {
                open = None;
            }
            i += 1;
            continue;
        }
        if bytes[i] == b'|' {
            // Do not span across a table cell pipe.
            if spans.iter().any(|s| {
                matches!(s.kind, SpanKind::TableRow { .. }) && s.range.start <= i && i < s.range.end
            }) {
                open = None;
            }
            i += 1;
            continue;
        }
        if bytes[i] == b'=' {
            let run_start = i;
            while i < len && bytes[i] == b'=' {
                i += 1;
            }
            let run_len = i - run_start;
            if run_len != 2 {
                continue;
            }
            // Count preceding backslashes to honor `\==`.
            let mut bs = 0;
            let mut k = run_start;
            while k > 0 && bytes[k - 1] == b'\\' {
                bs += 1;
                k -= 1;
            }
            if bs % 2 == 1 {
                continue;
            }
            if let Some(open_start) = open {
                let prev_char = text[open_start + 2..run_start].chars().next_back();
                if prev_char.is_some_and(|c| !c.is_whitespace()) {
                    out.push(Span::new(
                        SpanKind::Highlight,
                        open_start..run_start + 2,
                        vec![
                            Marker {
                                range: open_start..open_start + 2,
                                replacement: None,
                            },
                            Marker {
                                range: run_start..run_start + 2,
                                replacement: None,
                            },
                        ],
                    ));
                    open = None;
                    continue;
                }
            }
            // Try opening a new highlight here (no leading whitespace).
            let next_char = text[run_start + 2..].chars().next();
            if next_char.is_some_and(|c| !c.is_whitespace()) {
                open = Some(run_start);
            }
            continue;
        }
        i += 1;
    }
    out
}

fn parse_once(text: &str) -> Vec<Span> {
    let base = frontmatter_len(text).unwrap_or(0);
    let body = &text[base..];
    let options =
        Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TASKLISTS | Options::ENABLE_TABLES;
    let mut spans: Vec<Span> = Vec::new();
    let mut stack: Vec<Open> = Vec::new();
    let mut lists: Vec<bool> = Vec::new();
    let mut quote_depth = 0usize;
    let mut table_broken = false;

    for (event, range) in Parser::new_ext(body, options).into_offset_iter() {
        match event {
            Event::Start(tag) => {
                touch(&mut stack, &range);
                let mut open = Open::new(range);
                match tag {
                    Tag::Heading { level, .. } => open.kind = Some(SpanKind::Heading(level as u8)),
                    Tag::Strong => open.kind = Some(SpanKind::Strong),
                    Tag::Emphasis => open.kind = Some(SpanKind::Emphasis),
                    Tag::Strikethrough => open.kind = Some(SpanKind::Strikethrough),
                    Tag::Link { .. } => open.kind = Some(SpanKind::Link),
                    Tag::Image { .. } => open.kind = Some(SpanKind::Image),
                    Tag::CodeBlock(kind) => {
                        open.kind = Some(SpanKind::CodeBlock);
                        if let CodeBlockKind::Fenced(info) = &kind {
                            open.fenced = true;
                            open.language = crate::highlight::language_of(info).map(str::to_owned);
                        }
                    }
                    Tag::List(first) => lists.push(first.is_some()),
                    Tag::Item => {
                        open.kind = Some(SpanKind::ListItem {
                            ordered: lists.last().copied().unwrap_or(false),
                            depth: lists.len().saturating_sub(1) as u8,
                        });
                    }
                    Tag::BlockQuote(_) => {
                        quote_depth += 1;
                        match stack
                            .iter_mut()
                            .rev()
                            .find(|o| matches!(o.kind, Some(SpanKind::BlockQuote { .. })))
                        {
                            Some(outer) => outer.max_quote = outer.max_quote.max(quote_depth),
                            None => {
                                open.kind = Some(SpanKind::BlockQuote { depth: 0 });
                                open.max_quote = quote_depth;
                            }
                        }
                    }
                    Tag::Table(_) => table_broken = false,
                    Tag::TableHead => open.kind = Some(SpanKind::TableRow { header: true }),
                    Tag::TableRow => open.kind = Some(SpanKind::TableRow { header: false }),
                    Tag::TableCell => open.is_cell = true,
                    _ => {}
                }
                stack.push(open);
            }
            Event::End(end) => {
                match end {
                    TagEnd::List(_) => {
                        lists.pop();
                    }
                    TagEnd::BlockQuote(_) => quote_depth = quote_depth.saturating_sub(1),
                    TagEnd::Table => table_broken = false,
                    _ => {}
                }
                let Some(open) = stack.pop() else { continue };
                if open.is_cell {
                    if let Some(parent) = stack.last_mut() {
                        parent.cells.push(trim_blanks(body, &open.range));
                    }
                    continue;
                }
                if let Some(kind) = open.kind {
                    if matches!(kind, SpanKind::TableRow { header: false }) {
                        let (start, end) = (
                            line_start(body, open.range.start),
                            line_end(body, open.range.start),
                        );
                        if table_broken || !has_unescaped_pipe(&body[start..end]) {
                            table_broken = true;
                            continue;
                        }
                    }
                    finish(body, kind, &open, &mut spans);
                }
            }
            Event::Code(_) => {
                touch(&mut stack, &range);
                if let Some(span) = code_span(body, &range) {
                    spans.push(span);
                }
            }
            Event::TaskListMarker(checked) => {
                touch(&mut stack, &range);
                spans.push(Span::new(
                    SpanKind::Task { checked },
                    range.clone(),
                    vec![Marker {
                        range,
                        replacement: Some(if checked { "☑" } else { "☐" }),
                    }],
                ));
            }
            Event::Rule => {
                touch(&mut stack, &range);
                let range = trim_newlines(body, &range);
                let start = line_start(body, range.start);
                let (q_len, _) = quote_prefix(&body[start..range.start]);
                let rule_start = if body[start + q_len..range.start]
                    .bytes()
                    .all(|b| matches!(b, b' ' | b'\t'))
                {
                    start
                } else {
                    range.start
                };
                spans.push(Span::new(SpanKind::Rule, rule_start..range.end, Vec::new()));
            }
            _ => touch(&mut stack, &range),
        }
    }

    let mut out: Vec<Span> = Vec::with_capacity(spans.len() + 1);
    if base > 0 {
        let end = if text[..base].ends_with('\n') {
            base - 1
        } else {
            base
        };
        out.push(Span::new(SpanKind::FrontMatter, 0..end, Vec::new()));
    }
    out.extend(spans.into_iter().map(|s| s.shifted(base)));
    out.sort_by_key(|s| (s.range.start, Reverse(s.range.end)));
    out
}

/// The highlighted ranges of the code between the fences of the block `range` (absolute in
/// `body`). Fenced blocks nested inside quotes/callouts or list items have their quote prefix
/// and common list-prefix whitespace stripped before highlighting and mapped back to `body`.
fn code_tokens(
    body: &str,
    range: &Range<usize>,
    language: Option<&str>,
) -> Vec<(Range<usize>, Token)> {
    let Some(language) = language else {
        return Vec::new();
    };
    let first_line_start = line_start(body, range.start);
    let first_end = line_end(body, range.start).min(range.end);
    let first_line = &body[first_line_start..first_end];
    let (q_len, q_depth) = quote_prefix(first_line);
    let after_quote = &first_line[q_len..];
    let indent_bytes = after_quote.len() - after_quote.trim_start_matches([' ', '\t']).len();
    let fence_start = first_line_start + q_len + indent_bytes;
    // Whatever stands before the fence on its line must be only quote prefixes and whitespace.
    if range.start > fence_start || !after_quote[indent_bytes..].starts_with(['`', '~']) {
        return Vec::new();
    }
    let start = (first_end + 1).min(range.end);
    let last_start = line_start(body, range.end);
    let end = if last_start > range.start
        && is_fence_line_in_quote(&body[last_start..range.end], q_depth)
    {
        last_start
    } else {
        range.end
    };
    if start >= end {
        return Vec::new();
    }
    let prefix_cols: usize = after_quote[..indent_bytes]
        .chars()
        .map(|c| if c == '\t' { 4 } else { 1 })
        .sum();
    if q_depth == 0 && prefix_cols == 0 {
        return match crate::highlight::highlight(language, &body[start..end]) {
            Some(tokens) => tokens
                .iter()
                .map(|(r, t)| (r.start + start..r.end + start, *t))
                .collect(),
            None => Vec::new(),
        };
    }

    // Strip up to `q_depth` quote prefixes and `prefix_cols` leading spaces/tabs from each content
    // line before highlighting, recording `(stripped_start, body_content_start)` per line to map
    // tokens back to `body`.
    let mut stripped = String::with_capacity(end - start);
    let mut line_map: Vec<(usize, usize)> = Vec::new();
    let mut pos = start;
    while pos < end {
        let le = line_end(body, pos).min(end);
        let line_q = quote_prefix_up_to(&body[pos..le], q_depth);
        let content_start = pos + line_q;
        let mut cols = 0usize;
        let mut ws_end = content_start;
        for (rel, ch) in body[content_start..le].char_indices() {
            let step = match ch {
                ' ' => 1,
                '\t' => 4,
                _ => break,
            };
            if cols + step > prefix_cols {
                break;
            }
            cols += step;
            ws_end = content_start + rel + ch.len_utf8();
            if cols == prefix_cols {
                break;
            }
        }
        line_map.push((stripped.len(), ws_end));
        stripped.push_str(&body[ws_end..le]);
        if le < end && body.as_bytes()[le] == b'\n' {
            stripped.push('\n');
            pos = le + 1;
        } else {
            pos = le;
        }
    }

    let Some(tokens) = crate::highlight::highlight(language, &stripped) else {
        return Vec::new();
    };
    tokens
        .iter()
        .filter_map(|(r, t)| {
            let idx = line_map
                .partition_point(|&(s, _)| s <= r.start)
                .checked_sub(1)?;
            let (stripped_line_start, body_line_start) = line_map[idx];
            let delta = body_line_start - stripped_line_start;
            Some((r.start + delta..r.end + delta, *t))
        })
        .collect()
}

/// Pushes the finished span(s) of a container; ranges are relative to `body`.
fn finish(body: &str, kind: SpanKind, open: &Open, out: &mut Vec<Span>) {
    let range = open.range.clone();
    match kind {
        SpanKind::CodeBlock => {
            let mut range = trim_newlines(body, &range);
            let orig_start = range.start;
            let first_line_start = line_start(body, orig_start);
            let before_fence = &body[first_line_start..orig_start];
            let (q_len, q_depth) = quote_prefix(before_fence);
            let after_quote = &before_fence[q_len..];
            // Include leading quote prefixes and whitespace before an indented/quoted opening
            // fence (e.g. inside a callout or list item) so live rendering treats the opening
            // line as part of the code block.
            if open.fenced
                && !before_fence.is_empty()
                && after_quote.bytes().all(|b| matches!(b, b' ' | b'\t'))
            {
                range.start = first_line_start;
            }
            let mut markers = Vec::new();
            if open.fenced {
                let first_end = line_end(body, range.start).min(range.end);
                markers.push(marker(range.start..first_end));
                let last_start = line_start(body, range.end);
                let has_closing = last_start > range.start
                    && is_fence_line_in_quote(&body[last_start..range.end], q_depth);
                // Hide the list-item indentation prefix on content lines when the fenced block
                // is nested inside a list (either top-level or inside a callout/quote).
                let prefix_cols: usize = after_quote
                    .chars()
                    .map(|c| if c == '\t' { 4 } else { 1 })
                    .sum();
                if prefix_cols > 0 {
                    let content_end = if has_closing { last_start } else { range.end };
                    let mut pos = first_end;
                    while pos < content_end {
                        pos += 1;
                        if pos >= content_end {
                            break;
                        }
                        let le = line_end(body, pos).min(content_end);
                        let line_q = quote_prefix_up_to(&body[pos..le], q_depth);
                        let content_start = pos + line_q;
                        let mut cols = 0usize;
                        let mut ws_end = content_start;
                        for (rel, ch) in body[content_start..le].char_indices() {
                            let step = match ch {
                                ' ' => 1,
                                '\t' => 4,
                                _ => break,
                            };
                            if cols + step > prefix_cols {
                                break;
                            }
                            cols += step;
                            ws_end = content_start + rel + ch.len_utf8();
                            if cols == prefix_cols {
                                break;
                            }
                        }
                        if ws_end > content_start {
                            markers.push(marker(content_start..ws_end));
                        }
                        pos = le;
                    }
                }
                if has_closing {
                    markers.push(marker(last_start..range.end));
                }
            }
            let mut span = Span::new(kind, range.clone(), markers);
            span.tokens = code_tokens(body, &range, open.language.as_deref());
            out.push(span);
        }
        SpanKind::Heading(_) => {
            // ATX only: the line starts with up to three spaces and a `#`
            let start = range.start + body[range.clone()].len()
                - body[range.clone()].trim_start_matches(' ').len();
            if !body[start..].starts_with('#') {
                return;
            }
            let end = start + body[start..range.end].trim_end_matches(['\n', '\r']).len();
            let hashes = body[start..end].chars().take_while(|&c| c == '#').count();
            let after = body[start + hashes..end]
                .chars()
                .take_while(|&c| c == ' ' || c == '\t')
                .count();
            let content_start = open
                .first_child
                .map_or(start + hashes + after, |f| f.max(start + hashes));
            let mut markers = vec![marker(start..content_start.min(end))];
            if open.first_child.is_some() {
                let tail = open.last_child..end;
                let Some(slice) = body.get(tail.clone()) else {
                    return;
                };
                if slice.contains('#') && slice.chars().all(|c| c == '#' || c == ' ' || c == '\t') {
                    markers.push(marker(tail));
                }
            }
            out.push(Span::new(kind, start..end, markers));
        }
        SpanKind::Strong | SpanKind::Emphasis | SpanKind::Strikethrough => {
            let Some(first) = open.first_child else {
                return;
            };
            let (left, right) = (range.start..first, open.last_child..range.end);
            let marks = ['*', '_', '~'];
            if !only(body, &left, &marks) || !only(body, &right, &marks) {
                return;
            }
            out.push(Span::new(kind, range, vec![marker(left), marker(right)]));
        }
        SpanKind::Link => {
            let Some(first) = open.first_child else {
                return;
            };
            if first < range.start || open.last_child > range.end {
                return;
            }
            let markers = vec![
                marker(range.start..first),
                marker(open.last_child..range.end),
            ];
            out.push(Span::new(kind, range, markers));
        }
        SpanKind::Image => {
            let src = &body[range.clone()];
            if !src.starts_with("![") {
                return;
            }
            let Some(at) = src.rfind("](").or_else(|| src.rfind("][")) else {
                return;
            };
            let markers = vec![
                marker(range.start..range.start + 2),
                marker(range.start + at..range.end),
            ];
            out.push(Span::new(kind, range, markers));
        }
        SpanKind::ListItem { .. } => {
            let start = line_start(body, range.start);
            let first_end = line_end(body, start);
            let (q_len, q_depth) = quote_prefix(&body[start..first_end]);
            let marker_start = start + q_len;
            let Some(marker_end) = list_marker_end(body, marker_start) else {
                return;
            };
            let item_indent_len = body[marker_start..first_end]
                .bytes()
                .take_while(|b| matches!(b, b' ' | b'\t'))
                .count();
            let item_indent_cols = indent_cols(&body[marker_start..marker_start + item_indent_len]);
            let raw_end = trim_newlines(body, &range).end.max(marker_end);
            let mut end = first_end.min(raw_end).max(marker_end);
            let mut markers = vec![marker(marker_start..marker_end)];
            // Only keep lines that are actually indented under this list item (or belong to a
            // nested block inside it): unindented CommonMark lazy continuation lines right below
            // a list stay plain paragraphs instead of inheriting list indentation. Also hide
            // leading indentation on kept continuation lines outside child blocks, since Live
            // mode already indents the line via `LineBlock::indent`.
            let mut pos = first_end;
            while pos < raw_end {
                pos += 1;
                if pos > raw_end {
                    break;
                }
                let le = line_end(body, pos).min(raw_end);
                let in_child_block = out.iter().any(|s| {
                    matches!(s.kind, SpanKind::CodeBlock | SpanKind::ListItem { .. })
                        && s.range.start <= pos
                        && pos < s.range.end
                });
                if in_child_block {
                    end = le;
                } else {
                    let (eq_len, eq_depth) = quote_prefix_up_to_depth(&body[pos..le], q_depth);
                    if eq_depth < q_depth {
                        break;
                    }
                    let after_eq = &body[pos + eq_len..le];
                    let eq_ws = after_eq
                        .bytes()
                        .take_while(|b| matches!(b, b' ' | b'\t'))
                        .count();
                    if after_eq[eq_ws..].trim_end_matches('\r').is_empty() {
                        pos = le;
                        continue;
                    }
                    if indent_cols(&after_eq[..eq_ws]) <= item_indent_cols {
                        break;
                    }
                    end = le;
                    let (cq_len, _) = quote_prefix(&body[pos..le]);
                    let content_start = pos + cq_len;
                    let line = &body[content_start..le];
                    let ws_len = line
                        .bytes()
                        .take_while(|b| matches!(b, b' ' | b'\t'))
                        .count();
                    if ws_len > 0 && ws_len < line.len() {
                        markers.push(marker(content_start..content_start + ws_len));
                    }
                }
                pos = le;
            }
            while end > marker_end && body.as_bytes()[end - 1] == b'\r' {
                end -= 1;
            }
            out.push(Span::new(kind, start..end, markers));
        }
        SpanKind::BlockQuote { .. } => {
            let start = line_start(body, range.start);
            let end = trim_newlines(body, &range).end;
            let mut seg_start = start;
            let mut seg_end = start;
            let mut seg_markers = Vec::new();
            let mut seg_deepest = 0usize;
            let first_end = line_end(body, start).min(end);
            let mut seg_callout = crate::callout::parse_header_line(&body[start..first_end]);
            let mut split = false;
            let mut pos = start;
            while pos <= end {
                let le = line_end(body, pos).min(end);
                // Inside a nested fenced code block, only strip the quote depth of the block's
                // opening fence so `>` characters belonging to the code itself are preserved.
                let code_depth = out.iter().find_map(|s| {
                    (s.kind == SpanKind::CodeBlock && s.range.start <= pos && pos <= s.range.end)
                        .then(|| {
                            let open_end = super::markdown::line_end(body, s.range.start);
                            quote_prefix(&body[s.range.start..open_end]).1
                        })
                });
                // Split adjacent callouts (or a blockquote immediately followed by a callout
                // header) into separate spans so two callouts placed back-to-back never merge
                // into one card.
                if pos > seg_start
                    && code_depth.is_none()
                    && let Some(next_callout) = crate::callout::parse_header_line(&body[pos..le])
                {
                    let mut flush_end = seg_end;
                    while flush_end > seg_start && body.as_bytes()[flush_end - 1] == b'\r' {
                        flush_end -= 1;
                    }
                    let depth = seg_deepest.max(1) as u8;
                    let mut span = Span::new(
                        SpanKind::BlockQuote { depth },
                        seg_start..flush_end,
                        std::mem::take(&mut seg_markers),
                    );
                    span.callout = seg_callout.take();
                    out.push(span);
                    seg_start = pos;
                    seg_deepest = 0;
                    seg_callout = Some(next_callout);
                    split = true;
                }
                let (len, depth) = match code_depth {
                    Some(max_d) => (quote_prefix_up_to(&body[pos..le], max_d), max_d),
                    None => quote_prefix(&body[pos..le]),
                };
                if pos > seg_start && code_depth.is_none() && len == 0 {
                    // Stop before unquoted CommonMark lazy continuation lines (such as a table
                    // or plain paragraph directly below a blockquote/callout without a blank line)
                    // so they stay outside the quote as independent blocks.
                    break;
                }
                if len > 0 {
                    seg_markers.push(marker(pos..pos + len));
                    seg_deepest = seg_deepest.max(depth);
                }
                seg_end = le;
                if le >= end {
                    break;
                }
                pos = le + 1;
            }
            while seg_end > seg_start && body.as_bytes()[seg_end - 1] == b'\r' {
                seg_end -= 1;
            }
            let depth = if split {
                seg_deepest.max(1) as u8
            } else {
                seg_deepest.max(open.max_quote) as u8
            };
            let mut span = Span::new(
                SpanKind::BlockQuote { depth },
                seg_start..seg_end,
                seg_markers,
            );
            span.callout = seg_callout;
            out.push(span);
        }
        SpanKind::TableRow { header } => {
            let (start, end) = (line_start(body, range.start), line_end(body, range.start));
            let mut row = Span::new(kind, start..end, Vec::new());
            row.cells = open
                .cells
                .iter()
                .filter(|c| c.end <= end)
                .cloned()
                .collect();
            out.push(row);
            if header && end < body.len() {
                let (ds, de) = (end + 1, line_end(body, end + 1));
                if body[ds..de].contains('-') {
                    out.push(Span::new(SpanKind::TableDelimiter, ds..de, Vec::new()));
                }
            }
        }
        _ => {}
    }
}

/// Whether `s` (after stripping any quote prefix) is a GFM table delimiter row (e.g.
/// `| --- | :---: | ---: |` or `--- | ---`).
fn is_table_delimiter_body(s: &str) -> bool {
    let trimmed = s.trim();
    if !trimmed.contains('-') || !trimmed.contains('|') {
        return false;
    }
    if !trimmed
        .bytes()
        .all(|b| matches!(b, b'|' | b'-' | b':' | b' ' | b'\t'))
    {
        return false;
    }
    let inner = trimmed
        .strip_prefix('|')
        .unwrap_or(trimmed)
        .strip_suffix('|')
        .unwrap_or(trimmed);
    let mut cols = 0usize;
    for cell in inner.split('|') {
        let c = cell.trim();
        let c = c.strip_prefix(':').unwrap_or(c);
        let c = c.strip_suffix(':').unwrap_or(c);
        if c.is_empty() || !c.bytes().all(|b| b == b'-') {
            return false;
        }
        cols += 1;
    }
    cols > 0
}

/// Parses GFM tables that immediately follow a paragraph without a blank line.
///
/// `pulldown-cmark` does not allow a table to interrupt a paragraph, so deleting the blank line
/// between a paragraph and a table would otherwise collapse the table into plain text. We detect
/// such candidate tables and parse each table slice with `parse_once` so GFM column matching,
/// escaped pipes, cell ranges, and inline spans remain exact.
fn recover_interrupting_tables(text: &str, spans: &mut Vec<Span>) {
    let mut lines: Vec<(usize, usize)> = Vec::new();
    let mut pos = 0usize;
    for part in text.split('\n') {
        lines.push((pos, pos + part.len()));
        pos += part.len() + 1;
    }
    if lines.len() < 2 {
        return;
    }

    let is_blocked_line = |start: usize, end: usize, spans: &[Span]| -> bool {
        spans.iter().any(|s| {
            matches!(
                s.kind,
                SpanKind::CodeBlock
                    | SpanKind::FrontMatter
                    | SpanKind::TableRow { .. }
                    | SpanKind::TableDelimiter
                    | SpanKind::Heading(_)
                    | SpanKind::Rule
            ) && s.range.start < end
                && start < s.range.end
        })
    };

    let mut changed = false;
    let mut i = 0usize;
    while i + 1 < lines.len() {
        let (h_start, h_end) = lines[i];
        let (d_start, d_end) = lines[i + 1];
        if is_blocked_line(h_start, h_end, spans) || is_blocked_line(d_start, d_end, spans) {
            i += 1;
            continue;
        }
        let h_line = &text[h_start..h_end];
        let d_line = &text[d_start..d_end];
        let (_, hq_depth) = quote_prefix(h_line);
        let (dq_len, dq_depth) = quote_prefix(d_line);
        if hq_depth != dq_depth
            || !has_unescaped_pipe(h_line)
            || !is_table_delimiter_body(&d_line[dq_len..])
        {
            i += 1;
            continue;
        }

        let mut j = i + 2;
        while j < lines.len() {
            let (r_start, r_end) = lines[j];
            if is_blocked_line(r_start, r_end, spans) {
                break;
            }
            let r_line = &text[r_start..r_end];
            let (rq_len, rq_depth) = quote_prefix(r_line);
            if rq_depth != hq_depth
                || r_line[rq_len..].trim().is_empty()
                || !has_unescaped_pipe(r_line)
            {
                break;
            }
            j += 1;
        }

        let table_start = h_start;
        let table_end = lines[j - 1].1;
        let sub_spans = parse_table_slice(text, &lines[i..j], hq_depth);
        let has_header = sub_spans
            .iter()
            .any(|s| matches!(s.kind, SpanKind::TableRow { header: true }));
        let has_delim = sub_spans.iter().any(|s| s.kind == SpanKind::TableDelimiter);
        if !has_header || !has_delim {
            i += 1;
            continue;
        }

        // Drop any non-container spans that intersected the table (e.g. inline spans from the
        // paragraph pass) while keeping enclosing containers such as BlockQuote or ListItem.
        spans.retain(|s| {
            matches!(
                s.kind,
                SpanKind::BlockQuote { .. } | SpanKind::ListItem { .. } | SpanKind::FrontMatter
            ) || s.range.end <= table_start
                || s.range.start >= table_end
        });
        for s in sub_spans {
            if !matches!(s.kind, SpanKind::BlockQuote { .. } | SpanKind::FrontMatter) {
                spans.push(s);
            }
        }
        changed = true;
        i = j;
    }

    if changed {
        spans.sort_by_key(|s| (s.range.start, Reverse(s.range.end)));
    }
}

/// Runs `parse_once` on the lines of a candidate table and returns spans in document byte offsets.
/// When nested inside an indented list item (>= 4 leading spaces), strips the common indent so
/// `pulldown-cmark` does not treat the slice as an indented code block, then maps offsets back.
fn parse_table_slice(text: &str, table_lines: &[(usize, usize)], quote_depth: usize) -> Vec<Span> {
    let table_start = table_lines[0].0;
    let table_end = table_lines.last().unwrap().1;
    let min_spaces = table_lines
        .iter()
        .map(|&(s, e)| {
            let line = &text[s..e];
            let q = quote_prefix_up_to(line, quote_depth);
            line[q..].bytes().take_while(|&b| b == b' ').count()
        })
        .min()
        .unwrap_or(0);

    if min_spaces < 4 {
        return parse_once(&text[table_start..table_end])
            .into_iter()
            .map(|s| s.shifted(table_start))
            .collect();
    }

    // Build a dedented copy and record (dedented_start, doc_start, q_len) per line to remap.
    let mut dedented = String::with_capacity(table_end - table_start);
    let mut map: Vec<(usize, usize, usize)> = Vec::with_capacity(table_lines.len());
    for (idx, &(s, e)) in table_lines.iter().enumerate() {
        if idx > 0 {
            dedented.push('\n');
        }
        let line = &text[s..e];
        let q = quote_prefix_up_to(line, quote_depth);
        map.push((dedented.len(), s, q));
        dedented.push_str(&line[..q]);
        dedented.push_str(&line[q + min_spaces..]);
    }
    let remap = |offset: usize| -> usize {
        let idx = map
            .partition_point(|&(ds, _, _)| ds <= offset)
            .saturating_sub(1);
        let (ds, orig_s, q) = map[idx];
        let local = offset - ds;
        if local < q {
            orig_s + local
        } else {
            orig_s + local + min_spaces
        }
    };
    parse_once(&dedented)
        .into_iter()
        .map(|mut s| {
            s.range = remap(s.range.start)..remap(s.range.end);
            for m in &mut s.markers {
                m.range = remap(m.range.start)..remap(m.range.end);
            }
            for c in &mut s.cells {
                *c = remap(c.start)..remap(c.end);
            }
            s
        })
        .collect()
}

/// Whether a table body line contains an unescaped `|` pipe outside its quote prefix.
/// Plain lines immediately below a GFM table have no pipe and should stay paragraphs.
fn has_unescaped_pipe(line: &str) -> bool {
    let (q_len, _) = quote_prefix(line);
    let mut backslashes = 0usize;
    for c in line[q_len..].chars() {
        if c == '|' && backslashes.is_multiple_of(2) {
            return true;
        }
        backslashes = if c == '\\' { backslashes + 1 } else { 0 };
    }
    false
}

/// Whether `line` is a code fence (three or more backticks or tildes, nothing else).
fn is_fence_line(line: &str) -> bool {
    let line = line.trim_start_matches([' ', '\t']).trim_end();
    let Some(first) = line.chars().next().filter(|c| *c == '`' || *c == '~') else {
        return false;
    };
    line.len() >= 3 && line.chars().all(|c| c == first)
}

/// Whether `line` is a code fence after stripping up to `max_depth` leading quote markers.
fn is_fence_line_in_quote(line: &str, max_depth: usize) -> bool {
    let q = quote_prefix_up_to(line, max_depth);
    is_fence_line(&line[q..])
}

/// Byte offset (from `line_start`) where a list item's marker and the spaces after it end;
/// `None` if the line does not start with one.
fn list_marker_end(body: &str, line_start: usize) -> Option<usize> {
    let bytes = body.as_bytes();
    let mut i = line_start;
    while matches!(bytes.get(i), Some(b' ' | b'\t')) {
        i += 1;
    }
    match bytes.get(i)? {
        b'-' | b'*' | b'+' => i += 1,
        b'0'..=b'9' => {
            let digits = bytes[i..].iter().take_while(|b| b.is_ascii_digit()).count();
            i += digits;
            if !matches!(bytes.get(i), Some(b'.' | b')')) {
                return None;
            }
            i += 1;
        }
        _ => return None,
    }
    while matches!(bytes.get(i), Some(b' ' | b'\t')) {
        i += 1;
    }
    Some(i)
}

/// Column width of leading whitespace (a tab counts as 4 columns).
fn indent_cols(ws: &str) -> usize {
    ws.chars().map(|c| if c == '\t' { 4 } else { 1 }).sum()
}

/// Length of the `>` markers at the start of a quoted line and how many `>` there are.
pub(crate) fn quote_prefix(line: &str) -> (usize, usize) {
    quote_prefix_up_to_depth(line, usize::MAX)
}

/// Length in bytes of up to `max_depth` leading `>` quote markers at the start of `line`.
pub(crate) fn quote_prefix_up_to(line: &str, max_depth: usize) -> usize {
    quote_prefix_up_to_depth(line, max_depth).0
}

fn quote_prefix_up_to_depth(line: &str, max_depth: usize) -> (usize, usize) {
    let bytes = line.as_bytes();
    let (mut i, mut depth) = (0, 0);
    while depth < max_depth {
        let mut j = i;
        while j < i + 3 && bytes.get(j) == Some(&b' ') {
            j += 1;
        }
        if bytes.get(j) != Some(&b'>') {
            break;
        }
        j += 1;
        depth += 1;
        if bytes.get(j) == Some(&b' ') {
            j += 1;
        }
        i = j;
    }
    (i, depth)
}

/// A code span: the backtick runs at both ends are the markers.
fn code_span(body: &str, range: &Range<usize>) -> Option<Span> {
    let src = body.get(range.clone())?;
    let n = src.chars().take_while(|&c| c == '`').count();
    if n == 0 || src.len() < 2 * n || !src.ends_with(&"`".repeat(n)) {
        return None;
    }
    Some(Span::new(
        SpanKind::Code,
        range.clone(),
        vec![
            marker(range.start..range.start + n),
            marker(range.end - n..range.end),
        ],
    ))
}

/// The column alignments written in a table's delimiter row (`:--`, `:-:`, `--:`).
pub fn table_alignments(text: &str, delimiter: &Span) -> Vec<Align> {
    let Some(line) = text.get(delimiter.range.clone()) else {
        return Vec::new();
    };
    let (q_len, _) = quote_prefix(line);
    let line = line[q_len..]
        .trim()
        .trim_start_matches('|')
        .trim_end_matches('|');
    line.split('|')
        .map(|cell| {
            let cell = cell.trim();
            match (cell.starts_with(':'), cell.ends_with(':')) {
                (true, true) => Align::Center,
                (false, true) => Align::Right,
                _ => Align::Left,
            }
        })
        .collect()
}

/// The address an image points to (`![alt](src "title")`); `None` for reference images.
pub fn image_source(text: &str, span: &Span) -> Option<String> {
    image_destination(text.get(span.range.clone())?)
}

/// The address in the source text of an image or inline link, `[alt](src "title")`.
pub fn image_destination(src: &str) -> Option<String> {
    let at = src.rfind("](")?;
    let rest = src[at + 2..].strip_suffix(')')?.trim();
    let url = if let Some(inner) = rest.strip_prefix('<') {
        inner.split('>').next()?
    } else {
        rest.split_whitespace().next()?
    };
    Some(url.to_owned())
}

/// Width of the first indentation of a list line in `text`, 4 if there is none; a tab counts
/// as 4. This is the unit the file already uses to nest lists.
pub fn indent_unit(text: &str) -> usize {
    for line in text.lines() {
        let width: usize = line
            .chars()
            .take_while(|c| *c == ' ' || *c == '\t')
            .map(|c| if c == '\t' { 4 } else { 1 })
            .sum();
        let rest = line.trim_start_matches([' ', '\t']);
        let is_item = rest.starts_with(['-', '*', '+']) && rest[1..].starts_with(' ')
            || rest.split_once(['.', ')']).is_some_and(|(n, after)| {
                !n.is_empty() && n.chars().all(|c| c.is_ascii_digit()) && after.starts_with(' ')
            });
        if width > 0 && is_item {
            return width;
        }
    }
    4
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kinds(spans: &[Span]) -> Vec<SpanKind> {
        spans.iter().map(|s| s.kind).collect()
    }

    fn markers(span: &Span) -> Vec<Range<usize>> {
        span.markers.iter().map(|m| m.range.clone()).collect()
    }

    #[test]
    fn strong_emphasis_strikethrough_and_code() {
        let spans = parse("a **b** *c* ~~d~~ `e`");
        assert_eq!(
            kinds(&spans),
            [
                SpanKind::Strong,
                SpanKind::Emphasis,
                SpanKind::Strikethrough,
                SpanKind::Code
            ]
        );
        assert_eq!(spans[0].range, 2..7);
        assert_eq!(markers(&spans[0]), [2..4, 5..7]);
        assert_eq!(spans[1].range, 8..11);
        assert_eq!(markers(&spans[1]), [8..9, 10..11]);
        assert_eq!(spans[2].range, 12..17);
        assert_eq!(markers(&spans[2]), [12..14, 15..17]);
        assert_eq!(spans[3].range, 18..21);
        assert_eq!(markers(&spans[3]), [18..19, 20..21]);
    }

    #[test]
    fn underscore_markers_and_nesting() {
        let spans = parse("__a *b*__");
        assert_eq!(kinds(&spans), [SpanKind::Strong, SpanKind::Emphasis]);
        assert_eq!(markers(&spans[0]), [0..2, 7..9]);
        assert_eq!(spans[1].range, 4..7);
        assert_eq!(markers(&spans[1]), [4..5, 6..7]);
    }

    #[test]
    fn atx_heading_markers() {
        let spans = parse("## Title ##");
        assert_eq!(kinds(&spans), [SpanKind::Heading(2)]);
        assert_eq!(spans[0].range, 0..11);
        assert_eq!(markers(&spans[0]), [0..3, 8..11]);
        // no space after the hashes: not a heading (it is a tag)
        assert_eq!(kinds(&parse("#tag")), [SpanKind::Tag]);
        assert!(parse("####### x").is_empty());
        let plain = parse("# Hi\nnext");
        assert_eq!(plain[0].range, 0..4);
        assert_eq!(markers(&plain[0]), vec![0..2]);
    }

    #[test]
    fn setext_heading_is_not_a_span() {
        let spans = parse("Title\n=====");
        assert!(!spans.iter().any(|s| matches!(s.kind, SpanKind::Heading(_))));
    }

    #[test]
    fn link_markers() {
        let s = "[text](https://x.y \"t\")";
        let spans = parse(s);
        assert_eq!(kinds(&spans), [SpanKind::Link]);
        assert_eq!(markers(&spans[0]), [0..1, 5..s.len()]);
        let auto = parse("<https://x.y>");
        assert_eq!(kinds(&auto), [SpanKind::Link]);
        assert_eq!(markers(&auto[0]), [0..1, 12..13]);
    }

    #[test]
    fn task_markers() {
        let spans: Vec<Span> = parse("- [ ] a\n- [X] b")
            .into_iter()
            .filter(|s| matches!(s.kind, SpanKind::Task { .. }))
            .collect();
        assert_eq!(
            kinds(&spans),
            [
                SpanKind::Task { checked: false },
                SpanKind::Task { checked: true }
            ]
        );
        assert_eq!(spans[0].range, 2..5);
        assert_eq!(spans[0].markers[0].replacement, Some("☐"));
        assert_eq!(spans[1].range, 10..13);
        assert_eq!(spans[1].markers[0].replacement, Some("☑"));
    }

    #[test]
    fn unmatched_and_escaped_markers_give_no_span() {
        for text in ["**open", "snake_case_name", "2 * 3 * 4", "\\*not\\*"] {
            assert!(parse(text).is_empty(), "{text:?} gave {:?}", parse(text));
        }
    }

    #[test]
    fn code_block_content_is_not_styled() {
        let spans = parse("```\n**x**\n```");
        assert_eq!(kinds(&spans), [SpanKind::CodeBlock]);
    }

    #[test]
    fn frontmatter_is_one_span_and_offsets_stay_absolute() {
        let spans = parse("---\ntitle: **x**\n---\n**b**");
        assert_eq!(kinds(&spans), [SpanKind::FrontMatter, SpanKind::Strong]);
        assert_eq!(spans[0].range, 0..20);
        assert_eq!(spans[1].range, 21..26);
        assert_eq!(markers(&spans[1]), [21..23, 24..26]);
    }

    #[test]
    fn frontmatter_len_cases() {
        assert_eq!(frontmatter_len("---\na: 1\n---\nbody"), Some(13));
        assert_eq!(frontmatter_len("---\na: 1\n"), None);
        assert_eq!(frontmatter_len("---\na\n...\n"), Some(10));
        assert_eq!(frontmatter_len("x\n---\na\n---\n"), None);
        assert_eq!(frontmatter_len("---\na\n---"), Some(9));
        assert_eq!(frontmatter_len(""), None);
    }

    #[test]
    fn multibyte_offsets() {
        let text = "你好 **世界** 😀";
        let spans = parse(text);
        assert_eq!(kinds(&spans), [SpanKind::Strong]);
        assert_eq!(spans[0].range, 7..17);
        assert_eq!(markers(&spans[0]), [7..9, 15..17]);
        assert!(text.is_char_boundary(spans[0].range.start));
        assert!(text.is_char_boundary(spans[0].range.end));
    }
}

#[cfg(test)]
mod block_tests {
    use super::*;

    fn kinds(spans: &[Span]) -> Vec<SpanKind> {
        spans.iter().map(|s| s.kind).collect()
    }

    fn markers(span: &Span) -> Vec<Range<usize>> {
        span.markers.iter().map(|m| m.range.clone()).collect()
    }

    fn items(spans: &[Span]) -> Vec<&Span> {
        spans
            .iter()
            .filter(|s| matches!(s.kind, SpanKind::ListItem { .. }))
            .collect()
    }

    #[test]
    fn bullet_and_ordered_items() {
        let spans = parse("- a\n  - b\n1. c");
        let items = items(&spans);
        let list = |ordered, depth| SpanKind::ListItem { ordered, depth };
        assert_eq!(
            items.iter().map(|s| s.kind).collect::<Vec<_>>(),
            [list(false, 0), list(false, 1), list(true, 0)]
        );
        assert_eq!(markers(items[0]), vec![0..2]);
        assert_eq!(markers(items[1]), vec![4..8]);
        assert_eq!(markers(items[2]), vec![10..13]);
    }

    #[test]
    fn list_item_range_covers_continuation_lines() {
        let spans = parse("- a\n  more");
        let items = items(&spans);
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].range, 0..10);
        assert_eq!(markers(items[0]), vec![0..2, 4..6]);
    }

    #[test]
    fn list_item_stops_before_unindented_lazy_continuation_lines() {
        let text = "属性:\n- Schedule Types\n- Schedules\n命令:";
        let spans = parse(text);
        let list_items = items(&spans);
        assert_eq!(list_items.len(), 2);
        assert_eq!(&text[list_items[0].range.clone()], "- Schedule Types");
        assert_eq!(&text[list_items[1].range.clone()], "- Schedules");

        // Nested list followed by an unindented line stops both inner and outer items.
        let nested_plain = "- outer\n  - inner\n命令:";
        let nested_spans = parse(nested_plain);
        let nested_items = items(&nested_spans);
        assert_eq!(nested_items.len(), 2);
        assert_eq!(
            &nested_plain[nested_items[0].range.clone()],
            "- outer\n  - inner"
        );
        assert_eq!(&nested_plain[nested_items[1].range.clone()], "  - inner");

        // A line aligned with the parent item's content breaks out of the inner item only.
        let nested_parent = "- outer\n  - inner\n  outer cont";
        let parent_spans = parse(nested_parent);
        let parent_items = items(&parent_spans);
        assert_eq!(parent_items.len(), 2);
        assert_eq!(&nested_parent[parent_items[0].range.clone()], nested_parent);
        assert_eq!(&nested_parent[parent_items[1].range.clone()], "  - inner");

        // Quoted/callout list followed by an unindented quoted line stops the list item.
        let quoted = "> - Schedules\n> 命令:";
        let quoted_spans = parse(quoted);
        let quoted_items = items(&quoted_spans);
        assert_eq!(quoted_items.len(), 1);
        assert_eq!(&quoted[quoted_items[0].range.clone()], "> - Schedules");

        // Quoted list keeps genuinely indented continuation lines inside the quote.
        let quoted_cont = "> - Schedules\n>   more";
        let quoted_cont_spans = parse(quoted_cont);
        let quoted_cont_items = items(&quoted_cont_spans);
        assert_eq!(quoted_cont_items.len(), 1);
        assert_eq!(
            &quoted_cont[quoted_cont_items[0].range.clone()],
            quoted_cont
        );

        // Nested blockquote inside a list item stays in the list item while a following
        // unindented line breaks out.
        let nested_quote = "- a\n  > quote\n命令:";
        let nested_quote_spans = parse(nested_quote);
        let nested_quote_items = items(&nested_quote_spans);
        assert_eq!(nested_quote_items.len(), 1);
        assert_eq!(
            &nested_quote[nested_quote_items[0].range.clone()],
            "- a\n  > quote"
        );
    }

    #[test]
    fn task_item_keeps_its_task_span() {
        let spans = parse("- [ ] a");
        assert_eq!(
            kinds(&spans),
            [
                SpanKind::ListItem {
                    ordered: false,
                    depth: 0
                },
                SpanKind::Task { checked: false }
            ]
        );
        assert_eq!(markers(&spans[0]), vec![0..2]);
    }

    #[test]
    fn adjacent_callouts_without_blank_line_stay_separate_spans() {
        let text = "> [!tip] First\n> body 1\n> [!note] Second\n> body 2";
        let spans = parse(text);
        let quotes: Vec<&Span> = spans
            .iter()
            .filter(|s| matches!(s.kind, SpanKind::BlockQuote { .. }))
            .collect();
        assert_eq!(quotes.len(), 2, "{quotes:?}");
        assert_eq!(&text[quotes[0].range.clone()], "> [!tip] First\n> body 1");
        assert_eq!(
            quotes[0].callout.as_ref().map(|c| c.title.as_str()),
            Some("First")
        );
        assert_eq!(&text[quotes[1].range.clone()], "> [!note] Second\n> body 2");
        assert_eq!(
            quotes[1].callout.as_ref().map(|c| c.title.as_str()),
            Some("Second")
        );

        // Nested `> > [!note]` inside a callout must NOT split the outer callout.
        let nested = "> [!tip] Outer\n> > [!note] Inner";
        let nested_quotes: Vec<Span> = parse(nested)
            .into_iter()
            .filter(|s| matches!(s.kind, SpanKind::BlockQuote { .. }))
            .collect();
        assert_eq!(nested_quotes.len(), 1);
    }

    #[test]
    fn quote_markers_per_line_and_depth() {
        let spans = parse("> a\n> b");
        assert_eq!(kinds(&spans), [SpanKind::BlockQuote { depth: 1 }]);
        assert_eq!(markers(&spans[0]), [0..2, 4..6]);
        let nested = parse("> > a");
        assert_eq!(kinds(&nested), [SpanKind::BlockQuote { depth: 2 }]);
        assert_eq!(markers(&nested[0]), vec![0..4]);
    }

    #[test]
    fn rule_is_not_a_setext_heading_or_frontmatter() {
        assert_eq!(kinds(&parse("***")), [SpanKind::Rule]);
        let spans = parse("a\n\n---");
        assert_eq!(kinds(&spans), [SpanKind::Rule]);
        assert_eq!(spans[0].range, 3..6);
        assert!(parse("a\n---").is_empty());
        assert_eq!(kinds(&parse("---\nx\n---\ny")), [SpanKind::FrontMatter]);
    }

    #[test]
    fn table_rows_and_cells() {
        let text = "| a | b |\n|---|:-:|\n| 1 | 2 |";
        let spans = parse(text);
        assert_eq!(
            kinds(&spans),
            [
                SpanKind::TableRow { header: true },
                SpanKind::TableDelimiter,
                SpanKind::TableRow { header: false }
            ]
        );
        assert_eq!(spans[0].range, 0..9);
        assert_eq!(spans[0].cells, [2..3, 6..7]);
        assert_eq!(spans[1].range, 10..19);
        assert_eq!(spans[2].range, 20..29);
        assert_eq!(spans[2].cells, [22..23, 26..27]);
        assert_eq!(
            table_alignments(text, &spans[1]),
            [Align::Left, Align::Center]
        );
        let right = parse("| a |\n|--:|");
        assert_eq!(table_alignments("| a |\n|--:|", &right[1]), [Align::Right]);
    }

    #[test]
    fn table_edge_cases() {
        for text in [
            "| a | b |\n|---|---|\n| 1 |",
            "| a |\n|---|\n| 1 | 2 |",
            "| 你好 | 😀 |\n|---|---|\n| x | y |",
        ] {
            for span in parse(text) {
                for cell in &span.cells {
                    assert!(text.get(cell.clone()).is_some(), "{text:?} {cell:?}");
                    assert!(cell.end <= span.range.end);
                }
            }
        }
        let text = "| a\\|b | c |\n|---|---|";
        let spans = parse(text);
        assert_eq!(&text[spans[0].cells[0].clone()], "a\\|b");
        let text = "| `x\\|y` | c |\n|---|---|";
        let spans = parse(text);
        assert_eq!(&text[spans[0].cells[0].clone()], "`x\\|y`");
        // A plain line immediately below a table (no unescaped `|`) must not become a table row.
        let adjacent = "| a | b |\n|---|---|\n| 1 | 2 |\nplain text\n| 3 | 4 |";
        let adj_spans = parse(adjacent);
        let table_rows: Vec<&str> = adj_spans
            .iter()
            .filter(|s| matches!(s.kind, SpanKind::TableRow { .. }))
            .map(|s| &adjacent[s.range.clone()])
            .collect();
        assert_eq!(table_rows, ["| a | b |", "| 1 | 2 |"]);
    }

    fn code_blocks(text: &str) -> Vec<(usize, usize)> {
        parse(text)
            .iter()
            .filter(|s| s.kind == SpanKind::CodeBlock)
            .map(|s| (s.range.start, s.range.end))
            .collect()
    }

    #[test]
    fn a_fence_that_is_not_closed_is_not_a_code_block() {
        for text in [
            "```",
            "```\n",
            "```rust",
            "```rust\nlet x;",
            "~~~\nx",
            "> ```\n> x",
        ] {
            assert!(code_blocks(text).is_empty(), "{text:?}");
        }
        // the text after it is still Markdown
        let text = "```\n**bold** `c`";
        let spans = parse(text);
        assert!(
            spans.iter().any(|s| s.kind == SpanKind::Strong),
            "{spans:?}"
        );
        assert!(spans.iter().any(|s| s.kind == SpanKind::Code));
        assert!(spans.iter().all(|s| s.tokens.is_empty()));
    }

    #[test]
    fn closing_the_fence_makes_it_a_code_block() {
        assert_eq!(code_blocks("```\nx\n```"), [(0, 9)]);
        assert_eq!(code_blocks("a\n\n```rust\nlet x;\n```\n\nb"), [(3, 21)]);
        // a closed block before an unclosed one: only the closed one counts
        assert_eq!(code_blocks("```\na\n```\n\n```\nb"), [(0, 9)]);
        // two unclosed fences in a row (the second has an info string, so it cannot close)
        assert!(code_blocks("```a\nx\n```b\ny").is_empty());
    }

    #[test]
    fn indented_code_is_still_a_code_block() {
        assert_eq!(code_blocks("    code").len(), 1);
    }

    #[test]
    fn fenced_code_block_markers() {
        let spans = parse("```rust\nlet x;\n```");
        let block = spans
            .iter()
            .find(|s| s.kind == SpanKind::CodeBlock)
            .unwrap();
        assert_eq!(block.range, 0..18);
        assert_eq!(markers(block), [0..7, 15..18]);
        let indented = parse("    code");
        let block = indented
            .iter()
            .find(|s| s.kind == SpanKind::CodeBlock)
            .unwrap();
        assert!(block.markers.is_empty());
    }

    #[test]
    fn image_span_and_source() {
        let text = "![alt](a%20b.png \"t\")";
        let spans = parse(text);
        assert_eq!(kinds(&spans), [SpanKind::Image]);
        assert_eq!(markers(&spans[0]), [0..2, 5..text.len()]);
        assert_eq!(image_source(text, &spans[0]).as_deref(), Some("a%20b.png"));
    }

    #[test]
    fn lookalikes_are_not_blocks() {
        for text in ["-text", "1.5 meters", "| a |", "#tag", "a | b"] {
            let spans = parse(text);
            assert!(
                !spans.iter().any(|s| matches!(
                    s.kind,
                    SpanKind::ListItem { .. }
                        | SpanKind::Rule
                        | SpanKind::TableRow { .. }
                        | SpanKind::TableDelimiter
                        | SpanKind::BlockQuote { .. }
                )),
                "{text:?} gave {spans:?}"
            );
        }
    }

    #[test]
    fn indent_unit_reads_the_first_indentation() {
        assert_eq!(indent_unit("- a\n    - b"), 4);
        assert_eq!(indent_unit("- a"), 4);
        assert_eq!(indent_unit("- a\n\t- b"), 4);
        assert_eq!(indent_unit("- a\n  - b\n      - c"), 2);
    }

    #[test]
    fn highlight_spans_and_edge_cases() {
        let text = "a ==key== and ==**bold** `c`== end";
        let spans = parse(text);
        let hls: Vec<&Span> = spans
            .iter()
            .filter(|s| s.kind == SpanKind::Highlight)
            .collect();
        assert_eq!(hls.len(), 2);
        assert_eq!(&text[hls[0].range.clone()], "==key==");
        assert_eq!(markers(hls[0]), [2..4, 7..9]);
        assert_eq!(&text[hls[1].range.clone()], "==**bold** `c`==");

        // Rejected cases: inner spaces, escaped, 3+ equals, code, link URL, comment, blank line
        for nope in [
            "== spaced ==",
            "\\==escaped==",
            "===not===",
            "`==code==`",
            "```\n==block==\n```",
            "[text](https://example.com/?a==b==c)",
            "<!-- ==comment== -->",
            "==para1\n\npara2==",
        ] {
            let s = parse(nope);
            assert!(
                !s.iter().any(|sp| sp.kind == SpanKind::Highlight),
                "{nope:?} unexpectedly matched highlight: {s:?}"
            );
        }
    }

    #[test]
    fn cjk_emphasis_handles_quotes_and_brackets() {
        let sample = "建议说**“Thread 是底层承载网络（链路/网络层，提供 IPv6 能力）”**，避免混淆。";
        let spans = parse(sample);
        let strong: Vec<&Span> = spans
            .iter()
            .filter(|s| s.kind == SpanKind::Strong)
            .collect();
        assert_eq!(strong.len(), 1, "{spans:?}");
        assert_eq!(
            &sample[strong[0].range.clone()],
            "**“Thread 是底层承载网络（链路/网络层，提供 IPv6 能力）”**"
        );
        assert_eq!(strong[0].markers.len(), 2);

        for ok in [
            "**“重点”**是核心。",
            "这是**「重点」**内容。",
            "包含**（说明）**文字。",
            "查看**《规范》**和**【注意】**。",
            "说*“强调”*，不要混淆。",
        ] {
            let s = parse(ok);
            assert!(
                s.iter()
                    .any(|sp| matches!(sp.kind, SpanKind::Strong | SpanKind::Emphasis)),
                "{ok:?} did not match CJK emphasis: {s:?}"
            );
        }

        let both = "说***“重点”***，";
        let s = parse(both);
        assert!(s.iter().any(|sp| sp.kind == SpanKind::Strong), "{s:?}");
        assert!(s.iter().any(|sp| sp.kind == SpanKind::Emphasis), "{s:?}");

        for nope in [
            "a * b * c",
            "`**“code”**`",
            "<!-- **“comment”** -->",
            "\\**“escaped”**",
            "说**“未闭合",
            "说**“a”\n\n”**",
            "foo*\"bar\"*baz",
        ] {
            let s = parse(nope);
            assert!(
                !s.iter()
                    .any(|sp| matches!(sp.kind, SpanKind::Strong | SpanKind::Emphasis)),
                "{nope:?} unexpectedly matched emphasis: {s:?}"
            );
        }
    }

    #[test]
    fn table_immediately_after_paragraph_is_parsed() {
        let doc = concat!(
            "ScheduleTypeFeatures 定义了 Schedule 支持哪些配置方式。\n",
            "| Bit | Mask | 名称 | 含义 |\n",
            "| --- | --- | --- | --- |\n",
            "| 0 | `0x01` | **SupportsPresets** | 支持切换到指定预设 |\n",
            "| 1 | 0x02 | SupportsSetpoints | 支持直接设置目标温度 |\n",
            "后续段落\n",
        );
        let spans = parse(doc);
        let rows: Vec<(&SpanKind, Vec<&str>)> = spans
            .iter()
            .filter(|s| matches!(s.kind, SpanKind::TableRow { .. } | SpanKind::TableDelimiter))
            .map(|s| {
                (
                    &s.kind,
                    s.cells.iter().map(|r| &doc[r.clone()]).collect::<Vec<_>>(),
                )
            })
            .collect();
        assert_eq!(rows.len(), 4, "{spans:?}");
        assert_eq!(
            rows[0],
            (
                &SpanKind::TableRow { header: true },
                vec!["Bit", "Mask", "名称", "含义"]
            )
        );
        assert_eq!(rows[1].0, &SpanKind::TableDelimiter);
        assert_eq!(
            rows[2],
            (
                &SpanKind::TableRow { header: false },
                vec!["0", "`0x01`", "**SupportsPresets**", "支持切换到指定预设"]
            )
        );
        assert_eq!(
            rows[3],
            (
                &SpanKind::TableRow { header: false },
                vec!["1", "0x02", "SupportsSetpoints", "支持直接设置目标温度"]
            )
        );
        // Inline code and strong spans inside the recovered table remain intact.
        assert!(
            spans
                .iter()
                .any(|s| s.kind == SpanKind::Code && &doc[s.range.clone()] == "`0x01`")
        );
        assert!(
            spans
                .iter()
                .any(|s| s.kind == SpanKind::Strong
                    && &doc[s.range.clone()] == "**SupportsPresets**")
        );

        // Table immediately after a paragraph inside a callout also renders as a table.
        let in_callout = "> [!note] Title\n> Intro\n> | A | B |\n> | --- | --- |\n> | 1 | 2 |\n";
        let c_spans = parse(in_callout);
        assert_eq!(
            c_spans
                .iter()
                .filter(|s| matches!(s.kind, SpanKind::BlockQuote { .. }))
                .count(),
            1
        );
        assert_eq!(
            c_spans
                .iter()
                .filter(|s| matches!(s.kind, SpanKind::TableRow { .. }))
                .count(),
            2
        );
        assert_eq!(
            c_spans
                .iter()
                .filter(|s| s.kind == SpanKind::TableDelimiter)
                .count(),
            1
        );

        // Code blocks and mismatched column counts are never misparsed as tables.
        let in_code = "```\nPara\n| A | B |\n| --- | --- |\n| 1 | 2 |\n```\n";
        assert!(
            !parse(in_code)
                .iter()
                .any(|s| matches!(s.kind, SpanKind::TableRow { .. }))
        );
        let mismatched = "Para\n| A | B |\n| --- | --- | --- |\n| 1 | 2 |\n";
        assert!(
            !parse(mismatched)
                .iter()
                .any(|s| matches!(s.kind, SpanKind::TableRow { .. }))
        );
    }

    #[test]
    fn blockquote_stops_before_unquoted_lazy_continuation_table_or_paragraph() {
        let doc = concat!(
            "引子：\n",
            "> 《刻度》\n",
            "> 七岁和八岁之间，刚好放得下三本漫画。\n",
            "| 观察项 | 结果 |\n",
            "| --- | --- |\n",
            "| 是否获得新的用户输入 | 否 |\n",
        );
        let spans = parse(doc);
        let quote = spans
            .iter()
            .find(|s| matches!(s.kind, SpanKind::BlockQuote { .. }))
            .expect("blockquote span");
        assert_eq!(
            &doc[quote.range.clone()],
            "> 《刻度》\n> 七岁和八岁之间，刚好放得下三本漫画。"
        );
        let table_rows: Vec<&Span> = spans
            .iter()
            .filter(|s| matches!(s.kind, SpanKind::TableRow { .. }))
            .collect();
        assert_eq!(table_rows.len(), 2);
        assert!(table_rows[0].range.start > quote.range.end);

        // Plain unquoted paragraph directly below a blockquote or callout stays outside it.
        let with_para = "> [!note] 提示\n> 内容\n正文段落\n";
        let p_spans = parse(with_para);
        let callout = p_spans
            .iter()
            .find(|s| matches!(s.kind, SpanKind::BlockQuote { .. }))
            .expect("callout span");
        assert_eq!(&with_para[callout.range.clone()], "> [!note] 提示\n> 内容");
    }
}
