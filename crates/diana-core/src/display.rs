//! Display lines: one source line turned into what live rendering shows, with the markers of
//! elements the caret is not in removed, and a map between source and display offsets.

use std::{
    collections::BTreeSet,
    hash::{DefaultHasher, Hash, Hasher},
    ops::Range,
};

use crate::callout::{CalloutColor, CalloutFold};
use crate::highlight::Token;
use crate::markdown::{Marker, Span, SpanKind, image_destination};

/// How a run of display text is styled. `heading` is 0 for none.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct RunStyle {
    pub heading: u8,
    pub bold: bool,
    pub italic: bool,
    pub strike: bool,
    pub highlight: bool,
    pub code: bool,
    pub link: bool,
    /// An inline `#tag`.
    pub tag: bool,
    pub block_code: bool,
    pub front_matter: bool,
    /// A marker that is shown because the caret is in its element (drawn dimmed).
    pub marker: bool,
    pub delete_hint: bool,
    /// The run is a task checkbox standing in for `[ ]` / `[x]`; `Some(true)` when checked. The
    /// text of the run is only a placeholder of the right width, the UI draws the box itself.
    pub checkbox: Option<bool>,
    /// The syntax highlighting of a code block's code.
    pub token: Option<Token>,
}

/// A run of display text (display byte offsets) with one style.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct StyledRun {
    pub range: Range<usize>,
    pub style: RunStyle,
}

/// What a line of a code block is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum CodeLine {
    #[default]
    None,
    /// An opening or closing fence line, shown as source.
    Fence,
    /// A fence line of a block the selection is not in: it shows nothing and takes no room.
    HiddenFence,
    Content,
}

/// A table row as cells instead of text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TableLine {
    pub header: bool,
    /// The `|---|---|` row (it has no cells).
    pub delimiter: bool,
    /// The display of each cell's text.
    pub cells: Vec<LineDisplay>,
    /// Where each cell's text is in the source, relative to the start of the line.
    pub ranges: Vec<Range<usize>>,
}

/// A line that is one image.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct ImageLine {
    pub alt: String,
    /// The address as written in the note.
    pub source: String,
}

/// A line belonging to a callout block (`> [!type] title` and its body lines).
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct CalloutLine {
    /// Byte offset of the callout's opening header line in the document.
    pub start: usize,
    /// True on the first line (`> [!type] title`), false on body lines.
    pub header: bool,
    /// Whether this line is currently revealed as source (caret/selection touches it).
    pub revealed: bool,
    pub color: CalloutColor,
    pub icon: String,
    pub title: String,
    pub fold: CalloutFold,
    /// Whether the callout has at least one body line after the header.
    pub has_body: bool,
}

/// What a line looks like beyond its text: the block it belongs to. Pure data (levels and
/// strings); turning it into indents, bars and backgrounds is up to whoever draws it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LineBlock {
    /// List nesting level plus one for every line inside a list item, 0 outside lists.
    pub indent: u8,
    /// The bullet or number drawn left of the item's text (first line of an item only).
    pub gutter: Option<String>,
    /// Quote depth, 0 when the line is not in a quote.
    pub quote: u8,
    pub code: CodeLine,
    /// The language written after the opening fence, on that line when it is a
    /// [`CodeLine::HiddenFence`] (the block's corner label).
    pub code_label: Option<String>,
    /// The line is the first line of a fenced code block (so two blocks with nothing between
    /// them are still two boxes).
    pub code_start: bool,
    /// A horizontal rule (the text is empty).
    pub rule: bool,
    pub table: Option<TableLine>,
    pub image: Option<ImageLine>,
    /// Callout metadata when this line is part of a callout block.
    pub callout: Option<CalloutLine>,
}

impl LineBlock {
    fn hash_into(&self, h: &mut DefaultHasher) {
        self.indent.hash(h);
        self.gutter.hash(h);
        self.quote.hash(h);
        self.code.hash(h);
        self.code_label.hash(h);
        self.code_start.hash(h);
        self.rule.hash(h);
        self.image.hash(h);
        self.callout.hash(h);
        if let Some(t) = &self.table {
            (t.header, t.delimiter).hash(h);
            for cell in &t.cells {
                cell.shape_key().hash(h);
            }
        }
    }
}

/// A stretch of display text that corresponds to a stretch of source.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Chunk {
    display: Range<usize>,
    source: Range<usize>,
    /// The display text is a replacement, not a copy of the source.
    replaced: bool,
}

/// One source line as live rendering shows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LineDisplay {
    pub text: String,
    /// Runs covering all of `text`, without gaps.
    pub runs: Vec<StyledRun>,
    /// Heading level of the line, 0 when it is not a heading.
    pub heading: u8,
    /// The block the line belongs to (list, quote, code, table, ...).
    pub block: LineBlock,
    chunks: Vec<Chunk>,
    source_len: usize,
}

impl LineDisplay {
    /// The line as it is, in one default run.
    pub fn plain(line: &str) -> LineDisplay {
        LineDisplay {
            text: line.to_owned(),
            runs: if line.is_empty() {
                Vec::new()
            } else {
                vec![StyledRun {
                    range: 0..line.len(),
                    style: RunStyle::default(),
                }]
            },
            heading: 0,
            block: LineBlock::default(),
            chunks: if line.is_empty() {
                Vec::new()
            } else {
                vec![Chunk {
                    display: 0..line.len(),
                    source: 0..line.len(),
                    replaced: false,
                }]
            },
            source_len: line.len(),
        }
    }

    /// A hash of everything that decides how the line is shaped (text, runs, heading).
    pub fn shape_key(&self) -> u64 {
        let mut h = DefaultHasher::new();
        self.text.hash(&mut h);
        self.runs.hash(&mut h);
        self.heading.hash(&mut h);
        self.block.hash_into(&mut h);
        h.finish()
    }

    /// Display offset for a source offset (both relative to the line start). An offset inside
    /// a hidden marker maps to where the marker was.
    pub fn display_from_source(&self, local: usize) -> usize {
        for chunk in &self.chunks {
            if local < chunk.source.start {
                return chunk.display.start;
            }
            if local <= chunk.source.end {
                return if !chunk.replaced {
                    chunk.display.start + (local - chunk.source.start)
                } else if local == chunk.source.end && !chunk.source.is_empty() {
                    chunk.display.end
                } else {
                    chunk.display.start
                };
            }
        }
        self.text.len()
    }

    /// Source offset for a display offset. On the boundary between two chunks the next
    /// chunk's start wins; the end of the line maps to the end of the last chunk.
    ///
    /// At display offset 0 of a heading line (whose leading `# ` is hidden while unrevealed),
    /// map to source offset 0 so clicking or selecting the very left of a heading lands before
    /// the `#` markers instead of after them.
    pub fn source_from_display(&self, display: usize) -> usize {
        if display == 0 && self.heading > 0 && self.block.callout.is_none() && self.block.quote == 0
        {
            return 0;
        }
        for chunk in &self.chunks {
            if display < chunk.display.end {
                return if !chunk.replaced {
                    chunk.source.start + display.saturating_sub(chunk.display.start)
                } else if display <= chunk.display.start {
                    chunk.source.start
                } else {
                    chunk.source.end
                };
            }
        }
        self.chunks.last().map_or(self.source_len, |c| c.source.end)
    }
}

/// Whether the selection touches the span (both ends of the span included).
pub fn is_revealed(span: &Span, selection: &Range<usize>) -> bool {
    span.range.start <= selection.end && selection.start <= span.range.end
}

/// A hash of which spans are revealed by `selection`. Equal signatures mean every line looks
/// the same, so the layout only needs rebuilding when it changes.
pub fn reveal_signature(spans: &[Span], selection: &Range<usize>) -> u64 {
    let mut h = DefaultHasher::new();
    for (i, span) in spans.iter().enumerate() {
        if is_revealed(span, selection) {
            i.hash(&mut h);
        }
    }
    h.finish()
}

fn apply(style: &mut RunStyle, kind: SpanKind) {
    match kind {
        SpanKind::Heading(n) => style.heading = n,
        SpanKind::Strong => style.bold = true,
        SpanKind::Emphasis => style.italic = true,
        SpanKind::Strikethrough => style.strike = true,
        SpanKind::Highlight => style.highlight = true,
        SpanKind::Code => style.code = true,
        SpanKind::Link | SpanKind::Image => style.link = true,
        SpanKind::CodeBlock => style.block_code = true,
        SpanKind::Tag => style.tag = true,
        SpanKind::FrontMatter => style.front_matter = true,
        SpanKind::Task { .. }
        | SpanKind::ListItem { .. }
        | SpanKind::BlockQuote { .. }
        | SpanKind::Rule
        | SpanKind::TableRow { .. }
        | SpanKind::TableDelimiter => {}
    }
}

/// `range` (absolute) clipped to the line starting at `line_start`, relative to it.
fn clip(range: &Range<usize>, line_start: usize, len: usize) -> Range<usize> {
    let rel = |v: usize| v.saturating_sub(line_start).min(len);
    rel(range.start)..rel(range.end)
}

/// Whether `span` is an image and nothing else (except optional quote prefixes) is on the line.
fn alone_on_line(span: &Span, line: &str, line_start: usize) -> bool {
    let end = line_start + line.len();
    if span.range.start < line_start || span.range.end > end {
        return false;
    }
    let r = clip(&span.range, line_start, line.len());
    let before = &line[..r.start];
    let (q_len, _) = crate::markdown::quote_prefix(before);
    !r.is_empty() && before[q_len..].trim().is_empty() && line[r.end..].trim().is_empty()
}

/// Whether a fenced code block span has both opening and closing fences with at least one
/// content line between them.
fn code_block_has_code(span: &Span) -> bool {
    if span.markers.len() < 2 {
        return false;
    }
    let open = &span.markers[0];
    let Some(close) = span.markers.last() else {
        return false;
    };
    close.range.end == span.range.end && close.range.start > open.range.end + 1
}

/// Whether the markers of `span` are shown on this line. Block elements are decided per line
/// (the line the selection touches shows its source); inline elements by their own range.
fn revealed_for(span: &Span, line: &str, line_start: usize, selection: &Range<usize>) -> bool {
    let line_end = line_start + line.len();
    let touched = selection.start <= line_end && line_start <= selection.end;
    match span.kind {
        SpanKind::ListItem { .. } | SpanKind::Rule => touched,
        // blockquotes and callouts stay rendered in place instead of reverting to raw `> `
        SpanKind::BlockQuote { .. } => false,
        // table rows are always shown as cells and edited in place
        SpanKind::TableRow { .. } | SpanKind::TableDelimiter => false,
        SpanKind::CodeBlock => !code_block_has_code(span) || is_revealed(span, selection),
        SpanKind::Image if alone_on_line(span, line, line_start) => touched,
        _ => is_revealed(span, selection),
    }
}

/// The language named on an opening fence line (`c++` in `` ```c++ ``), if any.
fn fence_language(line: &str) -> Option<String> {
    let (q_len, _) = crate::markdown::quote_prefix(line);
    let info = line[q_len..].trim_start().trim_start_matches(['`', '~']);
    crate::highlight::language_of(info).map(str::to_owned)
}

/// What live rendering shows for the source line `line` (no newline) that starts at byte
/// `line_start` of the text. `spans` may hold any spans; those that miss the line are ignored.
pub fn display_line(
    line: &str,
    line_start: usize,
    spans: &[Span],
    selection: &Range<usize>,
) -> LineDisplay {
    let line_end = line_start + line.len();
    let relevant: Vec<&Span> = spans
        .iter()
        .filter(|s| s.range.start <= line_end && s.range.end >= line_start)
        .collect();
    display_line_for(line, line_start, &relevant, selection)
}

/// Like [`display_line`] for callers that already know which spans touch the line (an empty
/// list gives the plain line without looking at anything else).
pub fn display_line_for(
    line: &str,
    line_start: usize,
    relevant: &[&Span],
    selection: &Range<usize>,
) -> LineDisplay {
    display_line_with_hints(line, line_start, relevant, selection, &[])
}

pub fn display_line_with_hints(
    line: &str,
    line_start: usize,
    relevant: &[&Span],
    selection: &Range<usize>,
    hints: &[Range<usize>],
) -> LineDisplay {
    let len = line.len();
    let line_end = line_start + len;
    let on_line = |r: &Range<usize>| line_start <= r.start && r.end <= line_end;
    if relevant.is_empty() && !hints.iter().any(on_line) {
        return LineDisplay::plain(line);
    }

    // clipped spans with their markers; unrevealed markers are hidden or replaced
    struct Local<'a> {
        span: &'a Span,
        range: Range<usize>,
        revealed: bool,
        markers: Vec<(Range<usize>, &'a Marker)>,
        /// Highlighted ranges on this line (code blocks only).
        tokens: Vec<(Range<usize>, Token)>,
    }
    let locals: Vec<Local> = relevant
        .iter()
        .map(|s| Local {
            span: s,
            range: clip(&s.range, line_start, len),
            revealed: revealed_for(s, line, line_start, selection),
            markers: s
                .markers
                .iter()
                .map(|m| (clip(&m.range, line_start, len), m))
                .filter(|(r, m)| {
                    !r.is_empty() && m.range.start < line_end && m.range.end > line_start
                })
                .collect(),
            tokens: {
                // tokens are sorted: skip to the first one that reaches this line
                let all = &s.tokens;
                let from = all.partition_point(|(r, _)| r.end <= line_start);
                all[from..]
                    .iter()
                    .take_while(|(r, _)| r.start < line_end)
                    .map(|(r, t)| (clip(r, line_start, len), *t))
                    .collect()
            },
        })
        .collect();

    let mut cuts: BTreeSet<usize> = BTreeSet::from([0, len]);
    for r in hints.iter().filter(|r| on_line(r)) {
        cuts.extend([r.start - line_start, r.end - line_start]);
    }
    for l in &locals {
        cuts.extend([l.range.start, l.range.end]);
        for (r, _) in &l.tokens {
            cuts.extend([r.start, r.end]);
        }
        for (r, _) in &l.markers {
            cuts.extend([r.start, r.end]);
        }
    }
    let mut cuts: Vec<usize> = cuts.into_iter().collect();

    // the block the line belongs to; a few kinds replace the whole line
    let touched = selection.start <= line_end && line_start <= selection.end;
    let mut block = LineBlock::default();
    let whole_line = |block: LineBlock| LineDisplay {
        text: String::new(),
        runs: Vec::new(),
        heading: 0,
        block,
        chunks: Vec::new(),
        source_len: len,
    };
    let in_code_block = locals.iter().any(|l| {
        l.span.kind == SpanKind::CodeBlock
            && l.span.range.start <= line_start
            && line_end <= l.span.range.end
    });
    for l in &locals {
        let s = l.span;
        let covers = s.range.start <= line_start && line_end <= s.range.end;
        match s.kind {
            SpanKind::ListItem { ordered, depth } if covers && (!touched || in_code_block) => {
                block.indent = block.indent.max(depth + 1);
                if s.range.start == line_start
                    && let Some((r, _)) = l.markers.first()
                {
                    block.gutter = Some(if ordered {
                        line[r.clone()].trim().to_owned()
                    } else {
                        "•".to_owned()
                    });
                }
            }
            SpanKind::BlockQuote { .. } => {
                if let Some(callout) = &s.callout {
                    let is_header = s.range.start == line_start;
                    let has_body = s.range.end > line_end;
                    block.callout = Some(CalloutLine {
                        start: s.range.start,
                        header: is_header,
                        revealed: !is_header && touched,
                        color: callout.effective_color(),
                        icon: callout.effective_icon().to_owned(),
                        title: callout.display_title(),
                        fold: callout.fold,
                        has_body,
                    });
                    if !is_header && let Some((r, _)) = l.markers.first() {
                        let gt = line[r.clone()].matches('>').count();
                        if gt > 1 {
                            block.quote = (gt - 1) as u8;
                        }
                    }
                    if is_header && let Some(title) = crate::callout::title_range(line) {
                        let placeholder = line[title.clone()].is_empty();
                        let shown = if placeholder {
                            callout.display_title()
                        } else {
                            line[title.clone()].to_owned()
                        };
                        let mut display = LineDisplay::plain(&shown);
                        display.block = block;
                        display.source_len = len;
                        display.runs[0].style.bold = true;
                        display.runs[0].style.marker = placeholder;
                        display.chunks[0].source = title;
                        display.chunks[0].replaced = placeholder;
                        return display;
                    }
                } else if let Some((r, _)) = l.markers.first() {
                    block.quote = line[r.clone()].matches('>').count() as u8;
                }
            }
            SpanKind::CodeBlock if covers => {
                let has_code = code_block_has_code(s);
                let open_fence = s
                    .markers
                    .first()
                    .is_some_and(|m| m.range.start >= line_start && m.range.end <= line_end);
                let close_fence = s.markers.len() >= 2
                    && s.markers.last().is_some_and(|m| {
                        m.range.end == s.range.end
                            && m.range.start >= line_start
                            && m.range.end <= line_end
                    });
                let fence = open_fence || close_fence;
                block.code = if fence {
                    CodeLine::Fence
                } else {
                    CodeLine::Content
                };
                block.code_start = s.range.start >= line_start && s.range.start <= line_end;
                // a block the selection is not in shows its code only; the fences come back
                // while it is edited. An empty block keeps them, or nothing would be left.
                if fence && has_code && !is_revealed(s, selection) {
                    block.code = CodeLine::HiddenFence;
                    if open_fence {
                        block.code_label = fence_language(line);
                    }
                    return whole_line(block);
                }
            }
            SpanKind::Rule if covers && !touched => {
                block.rule = true;
                return whole_line(block);
            }
            SpanKind::TableDelimiter if covers => {
                block.table = Some(TableLine {
                    header: false,
                    delimiter: true,
                    cells: Vec::new(),
                    ranges: Vec::new(),
                });
                return whole_line(block);
            }
            SpanKind::TableRow { header } if covers => {
                let inline: Vec<&Span> = relevant
                    .iter()
                    .copied()
                    .filter(|o| {
                        matches!(
                            o.kind,
                            SpanKind::Strong
                                | SpanKind::Emphasis
                                | SpanKind::Strikethrough
                                | SpanKind::Highlight
                                | SpanKind::Code
                                | SpanKind::Link
                                | SpanKind::Image
                        )
                    })
                    .collect();
                let ranges: Vec<Range<usize>> = s
                    .cells
                    .iter()
                    .filter(|c| c.start >= line_start && c.end <= line_end)
                    .map(|c| c.start - line_start..c.end - line_start)
                    .collect();
                let cells = ranges
                    .iter()
                    .map(|r| {
                        display_line_with_hints(
                            &line[r.clone()],
                            line_start + r.start,
                            &inline,
                            selection,
                            hints,
                        )
                    })
                    .collect();
                block.table = Some(TableLine {
                    header,
                    delimiter: false,
                    cells,
                    ranges,
                });
                return whole_line(block);
            }
            // a picture on its own line is never shown as Markdown, the caret on it or not
            SpanKind::Image if alone_on_line(s, line, line_start) => {
                let r = clip(&s.range, line_start, len);
                let src = &line[r];
                if let (Some(source), Some(at)) = (image_destination(src), src.rfind("](")) {
                    block.image = Some(ImageLine {
                        alt: src[2..at].to_owned(),
                        source,
                    });
                    return whole_line(block);
                }
            }
            _ => {}
        }
    }

    // When a code block is nested inside a list item (`block.indent > 0`), the code box itself
    // is indented to align with the list item, so hide the list-prefix whitespace on every line
    // of the block (including while revealed) to avoid double-indenting inside the box.
    let code_indent_hide: Option<Range<usize>> = if block.code != CodeLine::None && block.indent > 0
    {
        let quote_end = locals
            .iter()
            .find(|l| matches!(l.span.kind, SpanKind::BlockQuote { .. }))
            .and_then(|l| l.markers.first())
            .map_or(0, |(r, _)| r.end);
        locals
            .iter()
            .find(|l| l.span.kind == SpanKind::CodeBlock)
            .and_then(|l| {
                let s = l.span;
                let is_fence_marker = |r: &Range<usize>| {
                    let abs_start = line_start + r.start;
                    let abs_end = line_start + r.end;
                    s.markers
                        .first()
                        .is_some_and(|m| m.range.start == abs_start && m.range.end == abs_end)
                        || (s.markers.len() >= 2
                            && s.markers.last().is_some_and(|m| {
                                m.range.end == s.range.end
                                    && m.range.start == abs_start
                                    && m.range.end == abs_end
                            }))
                };
                if let Some((r, _)) = l
                    .markers
                    .iter()
                    .find(|(r, _)| r.start == quote_end && !is_fence_marker(r))
                {
                    Some(r.clone())
                } else if block.code == CodeLine::Fence {
                    let ws = line[quote_end..]
                        .bytes()
                        .take_while(|b| matches!(b, b' ' | b'\t'))
                        .count();
                    (ws > 0).then_some(quote_end..quote_end + ws)
                } else {
                    None
                }
            })
    } else {
        None
    };
    if let Some(r) = &code_indent_hide
        && r.end < len
    {
        cuts.push(r.start);
        cuts.push(r.end);
        cuts.sort_unstable();
        cuts.dedup();
    }

    let mut text = String::new();
    let mut runs: Vec<StyledRun> = Vec::new();
    let mut chunks: Vec<Chunk> = Vec::new();
    let mut heading = 0;
    let mut skip_until = 0;

    for pair in cuts.windows(2) {
        let (a, b) = (pair[0], pair[1]);
        if a < skip_until {
            continue;
        }
        if code_indent_hide
            .as_ref()
            .is_some_and(|r| a >= r.start && b <= r.end)
        {
            continue;
        }
        let mut style = RunStyle::default();
        for l in &locals {
            if l.range.start <= a && b <= l.range.end {
                apply(&mut style, l.span.kind);
                if let Some((_, t)) = l.tokens.iter().find(|(r, _)| r.start <= a && b <= r.end) {
                    style.token = Some(*t);
                }
            }
        }
        heading = heading.max(style.heading);

        // is this interval inside the marker of an unrevealed span?
        let hidden = locals.iter().filter(|l| !l.revealed).find_map(|l| {
            l.markers
                .iter()
                .find(|(r, _)| r.start <= a && b <= r.end)
                .map(|(r, m)| (r.clone(), *m))
        });
        if let Some((marker_range, marker)) = hidden {
            if let Some(replacement) = marker.replacement
                && a == marker_range.start
            {
                let mut style = style;
                match replacement {
                    "\u{2611}" => style.checkbox = Some(true),
                    "\u{2610}" => style.checkbox = Some(false),
                    _ => {}
                }
                let start = text.len();
                text.push_str(replacement);
                runs.push(StyledRun {
                    range: start..text.len(),
                    style,
                });
                chunks.push(Chunk {
                    display: start..text.len(),
                    source: marker_range.clone(),
                    replaced: true,
                });
            }
            skip_until = skip_until.max(marker_range.end);
            continue;
        }

        for l in locals.iter().filter(|l| l.revealed) {
            if l.markers.iter().any(|(r, _)| r.start <= a && b <= r.end) {
                style.marker = true;
            }
        }
        let start = text.len();
        style.delete_hint = hints.iter().any(|r| r.contains(&(line_start + a)));
        text.push_str(&line[a..b]);
        runs.push(StyledRun {
            range: start..text.len(),
            style,
        });
        match chunks.last_mut() {
            Some(last) if !last.replaced && last.source.end == a && last.display.end == start => {
                last.source.end = b;
                last.display.end = text.len();
            }
            _ => chunks.push(Chunk {
                display: start..text.len(),
                source: a..b,
                replaced: false,
            }),
        }
    }

    // merge neighbouring runs of the same style
    let mut merged: Vec<StyledRun> = Vec::new();
    for run in runs {
        match merged.last_mut() {
            Some(last) if last.style == run.style && last.range.end == run.range.start => {
                last.range.end = run.range.end;
            }
            _ => merged.push(run),
        }
    }
    LineDisplay {
        text,
        runs: merged,
        heading,
        block,
        chunks,
        source_len: len,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::markdown::parse;

    fn line_of(text: &str, selection: Range<usize>) -> LineDisplay {
        let spans = parse(text);
        display_line(text, 0, &spans, &selection)
    }

    fn styles(d: &LineDisplay) -> Vec<(Range<usize>, RunStyle)> {
        d.runs.iter().map(|r| (r.range.clone(), r.style)).collect()
    }

    fn bold() -> RunStyle {
        RunStyle {
            bold: true,
            ..RunStyle::default()
        }
    }

    fn token_texts(d: &LineDisplay) -> Vec<(String, Token)> {
        d.runs
            .iter()
            .filter_map(|r| {
                r.style
                    .token
                    .map(|t| (d.text[r.range.clone()].to_owned(), t))
            })
            .collect()
    }

    #[test]
    fn code_lines_carry_their_syntax_tokens() {
        let text = "```rust\nlet a = 1; // n\n```";
        let spans = parse(text);
        let away = 100..100;
        let d = display_line("let a = 1; // n", 8, &spans, &away);
        let tokens = token_texts(&d);
        assert!(
            tokens.contains(&("let".to_owned(), Token::Keyword)),
            "{tokens:?}"
        );
        assert!(tokens.contains(&("1".to_owned(), Token::Number)));
        assert!(tokens.contains(&("// n".to_owned(), Token::Comment)));
        assert!(d.runs.iter().all(|r| r.style.block_code));
        // the same with the caret inside the line
        assert_eq!(
            token_texts(&display_line("let a = 1; // n", 8, &spans, &(12..12))),
            tokens
        );
        // fence lines have none
        assert!(token_texts(&display_line("```rust", 0, &spans, &away)).is_empty());
        assert!(token_texts(&display_line("```", 23, &spans, &away)).is_empty());
    }

    #[test]
    fn unknown_languages_are_not_highlighted_and_quoted_code_is_highlighted() {
        for text in ["```nope\nlet a = 1;\n```", "```\nlet a = 1;\n```"] {
            let spans = parse(text);
            let start = text.find('\n').unwrap() + 1;
            let d = display_line("let a = 1;", start, &spans, &(100..100));
            assert!(token_texts(&d).is_empty(), "{text:?}");
        }
        let quoted = "> ```rust\n> let a = 1;\n> ```";
        let spans = parse(quoted);
        let start = quoted.find('\n').unwrap() + 1;
        let d = display_line("> let a = 1;", start, &spans, &(100..100));
        let tokens = token_texts(&d);
        assert!(
            tokens.contains(&("let".to_owned(), Token::Keyword)),
            "{tokens:?}"
        );
        assert!(tokens.contains(&("1".to_owned(), Token::Number)));
    }

    #[test]
    fn unrevealed_markers_are_removed() {
        let d = line_of("a **b** c", 8..8);
        assert_eq!(d.text, "a b c");
        assert_eq!(
            styles(&d),
            [
                (0..2, RunStyle::default()),
                (2..3, bold()),
                (3..5, RunStyle::default())
            ]
        );
    }

    #[test]
    fn markers_show_when_the_caret_touches() {
        for caret in [2, 4, 7] {
            let d = line_of("a **b** c", caret..caret);
            assert_eq!(d.text, "a **b** c", "caret at {caret}");
            assert!(d.runs.iter().any(|r| r.style.marker));
        }
        let hidden = line_of("a **b** c", 1..1);
        assert_eq!(hidden.text, "a b c");
        let revealed = line_of("a **b** c", 4..4);
        assert!(revealed.runs[1].style.marker && revealed.runs[1].style.bold);
        assert!(!revealed.runs[2].style.marker && revealed.runs[2].style.bold);
    }

    #[test]
    fn nested_styles_combine() {
        let d = line_of("*a **b*** z", 11..11);
        assert_eq!(d.text, "a b z");
        let italic = RunStyle {
            italic: true,
            ..RunStyle::default()
        };
        let both = RunStyle {
            italic: true,
            bold: true,
            ..RunStyle::default()
        };
        assert_eq!(
            styles(&d),
            [(0..2, italic), (2..3, both), (3..5, RunStyle::default())]
        );
    }

    #[test]
    fn heading_hides_hashes_unless_the_caret_is_on_the_line() {
        let away = line_of("# Hi", 100..100);
        assert_eq!(away.text, "Hi");
        assert_eq!(away.heading, 1);
        // Clicking the leftmost edge of an unrevealed heading lands at source 0 (before `#`),
        // while clicking inside the text still maps into the heading body.
        assert_eq!(away.source_from_display(0), 0);
        assert_eq!(away.source_from_display(1), 3);
        let on = line_of("# Hi", 3..3);
        assert_eq!(on.text, "# Hi");
        assert_eq!(on.heading, 1);
        assert_eq!(on.source_from_display(0), 0);
    }

    #[test]
    fn task_marker_is_replaced() {
        assert_eq!(line_of("- [ ] x", 100..100).text, "☐ x");
        assert_eq!(line_of("- [x] x", 100..100).text, "☑ x");
        assert_eq!(line_of("- [ ] x", 3..3).text, "- [ ] x");
    }

    #[test]
    fn link_shows_only_its_text() {
        let d = line_of("[a](b)", 100..100);
        assert_eq!(d.text, "a");
        assert!(d.runs[0].style.link);
        let shown = line_of("[a](b)", 1..1);
        assert_eq!(shown.text, "[a](b)");
    }

    #[test]
    fn unmatched_markers_stay() {
        let d = line_of("**open", 100..100);
        assert_eq!(d.text, "**open");
        assert_eq!(styles(&d), [(0..6, RunStyle::default())]);
    }

    #[test]
    fn multi_line_span_is_clipped() {
        let text = "**a\nb**";
        let spans = parse(text);
        let first = display_line("**a", 0, &spans, &(50..50));
        let second = display_line("b**", 4, &spans, &(50..50));
        assert_eq!((first.text.as_str(), second.text.as_str()), ("a", "b"));
        assert!(first.runs[0].style.bold && second.runs[0].style.bold);
        let shown = display_line("**a", 0, &spans, &(0..0));
        assert_eq!(shown.text, "**a");
        let shown_second = display_line("b**", 4, &spans, &(0..0));
        assert_eq!(shown_second.text, "b**");
    }

    #[test]
    fn offset_mapping_with_hidden_markers_and_multibyte_text() {
        let text = "你好 **世界** 😀";
        let d = line_of(text, 100..100);
        assert_eq!(d.text, "你好 世界 😀");
        assert_eq!(d.display_from_source(0), 0);
        assert_eq!(d.display_from_source(3), 3);
        assert_eq!(d.display_from_source(7), 7); // start of the hidden `**`
        assert_eq!(d.display_from_source(8), 7); // inside it
        assert_eq!(d.display_from_source(9), 7); // start of the kept text
        assert_eq!(d.display_from_source(12), 10);
        assert_eq!(d.display_from_source(15), 13); // start of the closing `**`
        assert_eq!(d.display_from_source(17), 13);
        assert_eq!(d.display_from_source(text.len()), d.text.len());
        // back: a boundary goes to the start of the next chunk
        assert_eq!(d.source_from_display(0), 0);
        assert_eq!(d.source_from_display(7), 9);
        assert_eq!(d.source_from_display(10), 12);
        assert_eq!(d.source_from_display(13), 17);
        assert_eq!(d.source_from_display(d.text.len()), text.len());
        // round trip inside kept text
        for s in [0, 3, 6, 12, 18, 22] {
            assert_eq!(d.source_from_display(d.display_from_source(s)), s, "{s}");
        }
    }

    #[test]
    fn replacement_maps_to_its_edges() {
        // "- [ ] x" shows "☐ x" (the list marker is a gutter): ☐ is 3 bytes replacing 2..5
        let d = line_of("- [ ] x", 100..100);
        assert_eq!(d.text, "☐ x");
        assert_eq!(d.display_from_source(0), 0);
        assert_eq!(d.display_from_source(2), 0);
        assert_eq!(d.display_from_source(3), 0);
        assert_eq!(d.display_from_source(5), 3);
        assert_eq!(d.source_from_display(0), 2);
        assert_eq!(d.source_from_display(1), 5);
        assert_eq!(d.source_from_display(3), 5);
    }

    #[test]
    fn reveal_signature_changes_only_across_spans() {
        let text = "a **b** c **d** e";
        let spans = parse(text);
        let sig = |s: Range<usize>| reveal_signature(&spans, &s);
        assert_eq!(sig(4..4), sig(6..6));
        assert_ne!(sig(4..4), sig(12..12));
        assert_ne!(sig(4..4), sig(8..8));
        assert_eq!(sig(8..8), sig(9..9));
    }

    #[test]
    fn empty_line() {
        let d = display_line("", 0, &[], &(0..0));
        assert_eq!(d.text, "");
        assert!(d.runs.is_empty());
        assert_eq!(d.display_from_source(0), 0);
        assert_eq!(d.source_from_display(0), 0);
    }
}

#[cfg(test)]
mod block_tests {
    use super::*;
    use crate::markdown::parse;

    /// The display of every line of `text` for a selection.
    fn lines_of(text: &str, selection: Range<usize>) -> Vec<LineDisplay> {
        let spans = parse(text);
        let mut start = 0;
        text.split('\n')
            .map(|line| {
                let d = display_line(line, start, &spans, &selection);
                start += line.len() + 1;
                d
            })
            .collect()
    }

    #[test]
    fn unrevealed_bullet_hides_the_marker_and_sets_the_gutter() {
        let l = lines_of("- a\n  - b\n3. c\n\nplain", 100..100);
        assert_eq!(l[0].text, "a");
        assert_eq!(
            (l[0].block.indent, l[0].block.gutter.as_deref()),
            (1, Some("•"))
        );
        assert_eq!(l[1].text, "b");
        assert_eq!(
            (l[1].block.indent, l[1].block.gutter.as_deref()),
            (2, Some("•"))
        );
        assert_eq!(l[2].text, "c");
        assert_eq!(
            (l[2].block.indent, l[2].block.gutter.as_deref()),
            (1, Some("3."))
        );
        assert_eq!(l[4].text, "plain");
        assert_eq!(l[4].block, LineBlock::default());
    }

    #[test]
    fn continuation_lines_are_indented_without_a_gutter() {
        let l = lines_of("- a\n  more", 100..100);
        // Leading spaces of the continuation line are hidden because `block.indent` already
        // indents the line to align with the item's text.
        assert_eq!(l[1].text, "more");
        assert_eq!((l[1].block.indent, l[1].block.gutter.clone()), (1, None));
        assert_eq!(l[1].source_from_display(0), 2);
        assert_eq!(l[1].display_from_source(2), 0);
    }

    #[test]
    fn unindented_line_after_list_is_not_indented() {
        let l = lines_of("属性:\n- Schedule Types\n- Schedules\n命令:", 100..100);
        assert_eq!(l[0].text, "属性:");
        assert_eq!(l[0].block, LineBlock::default());
        assert_eq!(
            (l[1].block.indent, l[1].block.gutter.as_deref()),
            (1, Some("•"))
        );
        assert_eq!(
            (l[2].block.indent, l[2].block.gutter.as_deref()),
            (1, Some("•"))
        );
        assert_eq!(l[3].text, "命令:");
        assert_eq!(l[3].block, LineBlock::default());

        let nested = lines_of("- outer\n  - inner\n  outer cont\n命令:", 100..100);
        assert_eq!(
            (nested[1].block.indent, nested[1].block.gutter.as_deref()),
            (2, Some("•"))
        );
        assert_eq!(
            (nested[2].block.indent, nested[2].block.gutter.as_deref()),
            (1, None)
        );
        assert_eq!(nested[2].text, "outer cont");
        assert_eq!(nested[3].text, "命令:");
        assert_eq!(nested[3].block, LineBlock::default());

        let quoted = lines_of("> - Schedules\n> 命令:", 100..100);
        assert_eq!((quoted[0].block.indent, quoted[0].block.quote), (1, 1));
        assert_eq!((quoted[1].block.indent, quoted[1].block.quote), (0, 1));
        assert_eq!(quoted[1].text, "命令:");
    }

    #[test]
    fn fenced_code_block_inside_list_item_hides_fences_and_list_indent() {
        let doc = "1. Macos\n    ```bash\n    xcode-select --install\n    ```";
        let l = lines_of(doc, 0..0);
        assert_eq!(l[1].block.indent, 1);
        assert_eq!(l[1].block.code, CodeLine::HiddenFence);
        assert_eq!(l[1].block.code_label.as_deref(), Some("bash"));
        assert_eq!(l[2].block.indent, 1);
        assert_eq!(l[2].block.code, CodeLine::Content);
        assert_eq!(l[2].text, "xcode-select --install");
        assert_eq!(l[3].block.indent, 1);
        assert_eq!(l[3].block.code, CodeLine::HiddenFence);

        // Even while revealed (editing inside the code block), the box keeps its list indent
        // and hides the list-prefix whitespace so code does not double-indent inside the box.
        let inside = doc.find("xcode").unwrap();
        let rev = lines_of(doc, inside..inside);
        assert_eq!(rev[1].block.indent, 1);
        assert_eq!(rev[1].text, "```bash");
        assert_eq!(rev[2].block.indent, 1);
        assert_eq!(rev[2].text, "xcode-select --install");
        assert_eq!(rev[3].block.indent, 1);
        assert_eq!(rev[3].text, "```");

        // Starting a fenced code block right after a list marker hides the opening fence too.
        let inline_start = "1. ```\n   xcode-select --install\n   ```";
        let l2 = lines_of(inline_start, 200..200);
        assert_eq!(l2[0].block.gutter.as_deref(), Some("1."));
        assert_eq!(l2[0].text, "");
        assert_eq!(l2[1].block.code, CodeLine::Content);
        assert_eq!(l2[1].text, "xcode-select --install");
        assert_eq!(l2[2].block.code, CodeLine::HiddenFence);
    }

    #[test]
    fn revealed_item_shows_source() {
        let l = lines_of("- a\n- b", 1..1);
        assert_eq!(l[0].text, "- a");
        assert_eq!(l[0].block, LineBlock::default());
        assert_eq!(l[1].text, "b", "the other item stays rendered");
    }

    #[test]
    fn quote_lines() {
        let text = "> a\n>\n> > b";
        let l = lines_of(text, 100..100);
        assert_eq!((l[0].text.as_str(), l[0].block.quote), ("a", 1));
        assert_eq!((l[1].text.as_str(), l[1].block.quote), ("", 1));
        assert_eq!((l[2].text.as_str(), l[2].block.quote), ("b", 2));
        let on = lines_of(text, 2..2);
        assert_eq!((on[0].text.as_str(), on[0].block.quote), ("a", 1));
    }

    #[test]
    fn rule_line() {
        let l = lines_of("a\n\n---\nb", 100..100);
        assert_eq!(l[2].text, "");
        assert!(l[2].block.rule);
        let on = lines_of("a\n\n---\nb", 3..3);
        assert_eq!(on[2].text, "---");
        assert!(!on[2].block.rule);
    }

    #[test]
    fn hidden_fences_come_back_while_the_block_is_edited() {
        let text = "a\n```c++\nx\n```\nb";
        // outside the block: both fences are hidden, the code stays, the label is on the first
        let out = lines_of(text, 0..0);
        for i in [1, 3] {
            assert_eq!(out[i].block.code, CodeLine::HiddenFence);
            assert_eq!(out[i].text, "");
        }
        assert_eq!(out[1].block.code_label.as_deref(), Some("c++"));
        assert_eq!(out[3].block.code_label, None);
        assert_eq!(out[2].block.code, CodeLine::Content);
        assert_eq!(out[2].text, "x");
        // the caret anywhere in the block (a code line, a fence, its very ends) shows them
        for caret in [4, 9, 11, 13] {
            let l = lines_of(text, caret..caret);
            assert_eq!(l[1].block.code, CodeLine::Fence, "caret {caret}");
            assert_eq!(l[1].text, "```c++");
            assert_eq!(l[3].block.code, CodeLine::Fence);
            assert_eq!(l[1].block.code_label, None);
        }
        // the lines around the block are not touched
        assert_eq!(lines_of(text, 0..0)[4].text, "b");
        // no language, no label
        assert_eq!(lines_of("```\nx\n```", 100..100)[0].block.code_label, None);
        // an empty block keeps its fences, or it would vanish
        let empty = lines_of("```\n```", 100..100);
        assert_eq!(empty[0].block.code, CodeLine::Fence);
        assert_eq!(empty[0].text, "```");
        // a block with one blank line is not empty
        assert_eq!(
            lines_of("```\n\n```", 100..100)[0].block.code,
            CodeLine::HiddenFence
        );
    }

    #[test]
    fn the_reveal_signature_follows_the_selection_in_and_out_of_a_block() {
        let text = "a\n```\nx\n```\nb";
        let spans = parse(text);
        assert_ne!(
            reveal_signature(&spans, &(0..0)),
            reveal_signature(&spans, &(7..7))
        );
    }

    #[test]
    fn code_block_lines() {
        // the caret is inside, so the fences show as source
        let l = lines_of("```\n**x**\n```", 5..5);
        assert_eq!(l[0].block.code, CodeLine::Fence);
        assert_eq!(l[0].text, "```");
        assert!(
            l[0].runs
                .iter()
                .all(|r| r.style.marker && r.style.block_code)
        );
        assert_eq!(l[1].block.code, CodeLine::Content);
        assert_eq!(l[1].text, "**x**");
        assert!(
            l[1].runs
                .iter()
                .all(|r| r.style.block_code && !r.style.bold && !r.style.marker)
        );
        assert_eq!(l[2].block.code, CodeLine::Fence);
    }

    #[test]
    fn table_row_cells() {
        let text = "| **a** | b |\n|---|---|\n| 1 | 2 |";
        let l = lines_of(text, 100..100);
        let head = l[0].block.table.as_ref().unwrap();
        assert!(head.header && !head.delimiter);
        assert_eq!(head.cells.len(), 2);
        assert_eq!(head.cells[0].text, "a");
        assert!(head.cells[0].runs[0].style.bold);
        assert_eq!(head.cells[1].text, "b");
        assert_eq!(l[0].text, "");
        assert!(l[1].block.table.as_ref().unwrap().delimiter);
        let body = l[2].block.table.as_ref().unwrap();
        assert!(!body.header);
        assert_eq!(body.cells[1].text, "2");
        assert_eq!(body.ranges, [2..3, 6..7]);
        // rows stay cells while the caret is in them (they are edited in place)
        let on = lines_of(text, 25..25);
        assert!(on[2].block.table.is_some());
        assert_eq!(on[2].text, "");
        assert!(on[0].block.table.is_some());
    }

    #[test]
    fn image_line() {
        let l = lines_of("![alt](a.png)", 100..100);
        let image = l[0].block.image.as_ref().unwrap();
        assert_eq!(
            (image.alt.as_str(), image.source.as_str()),
            ("alt", "a.png")
        );
        assert_eq!(l[0].text, "");
        // with the caret on it the picture stays a picture (it is not turned back into Markdown)
        let on = lines_of("![alt](a.png)", 3..3);
        assert_eq!(on[0].text, "");
        assert_eq!(on[0].block.image, l[0].block.image);
        // one that cannot be read as a picture is text, and shows its Markdown to edit
        let broken = lines_of("![alt](", 3..3);
        assert!(broken[0].block.image.is_none());
        let inline = lines_of("see ![alt](a.png)", 100..100);
        assert_eq!(inline[0].text, "see alt");
        assert!(inline[0].block.image.is_none());
        assert!(inline[0].runs.last().unwrap().style.link);
    }

    #[test]
    fn lookalike_lines_are_plain() {
        for text in ["-text", "1.5 meters", "a | b", "#tag"] {
            let l = lines_of(text, 100..100);
            assert_eq!(l[0].block, LineBlock::default(), "{text}");
            assert_eq!(l[0].text, text);
        }
    }

    #[test]
    fn shape_key_differs_by_block_data() {
        let item = &lines_of("- a", 100..100)[0];
        let plain = &lines_of("a", 100..100)[0];
        assert_eq!(item.text, plain.text);
        assert_ne!(item.shape_key(), plain.shape_key());
    }

    #[test]
    fn callout_nests_blocks_without_nesting_callouts() {
        let text = concat!(
            "> [!tip] Title\n",
            "> ## Heading\n",
            "> - bullet\n",
            "> - [ ] task\n",
            "> ---\n",
            "> ![pic](a.png)\n",
            "> ```rust\n",
            "> let x = 1;\n",
            "> ```\n",
            "> | a | b |\n",
            "> | :--- | ---: |\n",
            "> | 1 | 2 |\n",
            "> > [!note] not a nested callout",
        );
        let l = lines_of(text, 999..999);
        assert!(l[0].block.callout.as_ref().is_some_and(|c| c.header));
        // Heading inside callout
        assert!(l[1].block.callout.is_some());
        assert_eq!(l[1].heading, 2);
        assert_eq!(l[1].text, "Heading");
        // Bullet list inside callout
        assert!(l[2].block.callout.is_some());
        assert_eq!(l[2].block.indent, 1);
        assert_eq!(l[2].block.gutter.as_deref(), Some("•"));
        assert_eq!(l[2].text, "bullet");
        // Task list inside callout
        assert!(l[3].block.callout.is_some());
        assert_eq!(l[3].block.indent, 1);
        assert_eq!(l[3].text, "☐ task");
        // Horizontal rule inside callout
        assert!(l[4].block.callout.is_some());
        assert!(l[4].block.rule);
        // Standalone image inside callout
        assert!(l[5].block.callout.is_some());
        assert_eq!(
            l[5].block.image.as_ref().map(|i| i.source.as_str()),
            Some("a.png")
        );
        // Fenced code block inside callout with hidden fences and syntax highlighting
        assert!(l[6].block.callout.is_some());
        assert_eq!(l[6].block.code, CodeLine::HiddenFence);
        assert_eq!(l[6].block.code_label.as_deref(), Some("rust"));
        assert!(l[7].block.callout.is_some());
        assert_eq!(l[7].block.code, CodeLine::Content);
        assert_eq!(l[7].text, "let x = 1;");
        let tokens: Vec<_> = l[7]
            .runs
            .iter()
            .filter_map(|r| {
                r.style
                    .token
                    .map(|t| (l[7].text[r.range.clone()].to_owned(), t))
            })
            .collect();
        assert!(
            tokens.contains(&("let".to_owned(), Token::Keyword)),
            "{tokens:?}"
        );
        assert_eq!(l[8].block.code, CodeLine::HiddenFence);
        // Table inside callout
        assert!(l[9].block.callout.is_some());
        assert!(l[9].block.table.as_ref().is_some_and(|t| t.header));
        assert!(l[10].block.table.as_ref().is_some_and(|t| t.delimiter));
        assert!(l[11].block.table.as_ref().is_some_and(|t| !t.header));
        // Nested `> > [!note]` renders as an inner quote bar, NOT a nested callout
        assert!(l[12].block.callout.as_ref().is_some_and(|c| !c.header));
        assert_eq!(l[12].block.quote, 1);
        assert_eq!(l[12].text, "[!note] not a nested callout");
    }
}
