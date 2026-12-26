use super::*;

#[derive(Clone, Copy)]
enum Flow {
    Break,
    Body,
    Heading(u8),
    List,
    Quote,
    Rule,
    Table,
    Frame(Pixels),
}

impl Flow {
    fn gap_after(
        self,
        previous: Self,
        typography: &Typography,
        em: Pixels,
        new_item: bool,
    ) -> Pixels {
        use Flow::*;
        let block = px(typography.block_margin.max(0.0));
        let heading =
            |level| crate::editor::style::heading_padding(level, em, typography.heading_spacing);
        match (previous, self) {
            (Frame(bottom), Frame(top)) => (top - bottom).max(Pixels::ZERO),
            (_, Frame(top)) => top,
            (Break, _) | (_, Break | Table) => Pixels::ZERO,
            (Frame(bottom), Heading(level)) => (heading(level).0 - bottom).max(Pixels::ZERO),
            (Frame(_), _) => Pixels::ZERO,
            (_, Heading(level)) => heading(level).0,
            (Heading(level), _) => heading(level).1,
            (List, List) if new_item => px(typography.list_item_spacing.max(0.0)),
            (List, List) | (Quote, Quote) => Pixels::ZERO,
            (Body, Body) => px(typography.paragraph_spacing.max(0.0)),
            (Body, List | Quote) => block * 0.5,
            (Table, _) => block,
            _ => block * 0.6,
        }
    }
}

impl EditorLayout {
    /// Sets each line's padding (blocks, headings, paragraphs and list items) and heights,
    /// and stacks the lines from the top.
    pub(super) fn arranged(mut self, input: &LayoutInput, metrics: &BlockMetrics) -> EditorLayout {
        let typography = &input.setup.typography;
        let live = input.spans.is_some();
        let blocks = input.blocks;
        let callout_folds = input.callout_folds;
        // Compute callout fold state per run so folded body lines take zero height.
        let n = self.lines.len();
        let mut callout_starts: Vec<Option<usize>> = Vec::with_capacity(n);
        let mut callout_is_header: Vec<bool> = Vec::with_capacity(n);
        for line in &self.lines {
            let c = line.display.as_ref().and_then(|d| d.block.callout.as_ref());
            callout_starts.push(c.map(|c| c.start));
            callout_is_header.push(c.is_some_and(|c| c.header));
        }
        let mut callout_folded = vec![false; n];
        let mut callout_last_visible = vec![false; n];
        let mut idx = 0;
        while idx < n {
            let Some(c_start) = callout_starts[idx] else {
                idx += 1;
                continue;
            };
            let first = idx;
            while idx + 1 < n && callout_starts[idx + 1] == Some(c_start) {
                idx += 1;
            }
            let last = idx;
            let header = self.lines[first]
                .display
                .as_ref()
                .and_then(|d| d.block.callout.as_ref());
            let default_folded =
                header.is_some_and(|c| c.fold == diana_core::callout::CalloutFold::Collapsed);
            let any_body_revealed = (first + 1..=last).any(|j| {
                self.lines[j]
                    .display
                    .as_ref()
                    .and_then(|d| d.block.callout.as_ref())
                    .is_some_and(|c| c.revealed)
            });
            let folded = last > first
                && header
                    .is_some_and(|header| header.fold != diana_core::callout::CalloutFold::None)
                && !any_body_revealed
                && callout_folds
                    .get(&c_start)
                    .copied()
                    .unwrap_or(default_folded);
            if folded {
                for slot in &mut callout_folded[first + 1..=last] {
                    *slot = true;
                }
                callout_last_visible[first] = true;
            } else {
                callout_last_visible[last] = true;
            }
            idx += 1;
        }
        for (line, &folded) in self.lines.iter_mut().zip(&callout_folded) {
            line.callout_folded = folded;
        }

        let codes: Vec<bool> = self
            .lines
            .iter()
            .map(|l| l.code != CodeLine::None)
            .collect();
        let starts: Vec<bool> = self
            .lines
            .iter()
            .map(|l| l.display.as_ref().is_some_and(|d| d.block.code_start))
            .collect();
        let mut y = Pixels::ZERO;
        let mut previous = Flow::Break;
        let mut previous_diagram = None;
        for (i, line) in self.lines.iter_mut().enumerate() {
            let diagram = line.diagram_block.map(|(start, _)| start);
            let diagram_start = diagram.is_some() && diagram != previous_diagram;
            let code_start = codes[i] && (i == 0 || !codes[i - 1] || starts[i]);
            previous_diagram = diagram;
            let table = line.table.as_ref().map(|t| t.delimiter);
            let image_height = line.image.as_ref().map(|s| s.height);
            let card_height = line.card.as_ref().map(|s| s.height);
            let rows_height = match (table, image_height, card_height) {
                _ if line.callout_folded => Pixels::ZERO,
                (_, Some(h), _) => h,
                (_, _, Some(h)) => h,
                // the `|---|` row is not drawn: the header's bottom border stands for it
                (Some(true), _, _) => Pixels::ZERO,
                (Some(false), _, _) => line
                    .cells
                    .iter()
                    .map(|c| c.shaped.size(line.line_height).height)
                    .fold(line.line_height, Pixels::max),
                // a hidden fence or hidden front matter takes no vertical space
                (None, None, None)
                    if line.front_matter_hidden
                        || line.diagram_hidden
                        || line.card_hidden
                        || line.code == CodeLine::HiddenFence =>
                {
                    Pixels::ZERO
                }
                (None, None, None) => line
                    .shaped
                    .as_ref()
                    .map_or(line.height - line.pad_top - line.pad_bottom, |s| {
                        s.size(line.line_height).height
                    }),
            };
            let table_pad = match table {
                Some(false) => metrics.table_cell_padding * 0.4,
                _ => Pixels::ZERO,
            };
            let heading_level = line.display.as_ref().map_or(0, |d| d.heading);
            let is_code_end = codes[i] && (i + 1 == n || !codes[i + 1] || starts[i + 1]);
            let block = line.display.as_ref().map(|display| &display.block);
            let flow = if !live || line.callout_folded {
                Flow::Break
            } else if callout_is_header[i] {
                Flow::Frame(metrics.callout_margin)
            } else if image_height.is_some() || card_height.is_some() {
                Flow::Frame(metrics.image_padding)
            } else if table.is_some() {
                Flow::Table
            } else if code_start {
                Flow::Frame(metrics.code_margin)
            } else if codes[i]
                || line.front_matter_hidden
                || line.diagram_hidden
                || line.card_hidden
            {
                Flow::Break
            } else if heading_level > 0 {
                Flow::Heading(heading_level)
            } else if line.rule {
                Flow::Rule
            } else if block.is_some_and(|block| block.indent > 0) {
                Flow::List
            } else if line.quote > 0 {
                Flow::Quote
            } else if line.len == 0 || callout_starts[i].is_some() {
                Flow::Break
            } else {
                Flow::Body
            };
            let new_item = block.is_some_and(|block| block.gutter.is_some());
            line.outer_top = flow.gap_after(previous, typography, metrics.code_padding_x, new_item);
            if !line.callout_folded && !line.diagram_hidden && !line.card_hidden {
                previous = if callout_last_visible[i] {
                    Flow::Frame(metrics.callout_margin)
                } else if callout_is_header[i] {
                    Flow::Break
                } else if is_code_end {
                    Flow::Frame(metrics.code_margin)
                } else {
                    flow
                };
            }
            line.pad_top = if line.callout_folded {
                Pixels::ZERO
            } else if callout_is_header[i] {
                line.outer_top + metrics.callout_padding_y
            } else if table.is_some() {
                table_pad
            } else if code_start {
                let label = line
                    .display
                    .as_ref()
                    .is_some_and(|d| d.block.code_label.is_some());
                line.outer_top
                    + metrics.code_padding_y
                    + if label {
                        metrics.code_label_band
                    } else {
                        Pixels::ZERO
                    }
            } else {
                line.outer_top
            };
            line.pad_bottom = if line.callout_folded {
                Pixels::ZERO
            } else if callout_last_visible[i] {
                let inner_bottom = if is_code_end {
                    metrics.code_padding_y
                } else if image_height.is_some() || card_height.is_some() {
                    metrics.image_padding
                } else if table.is_some() {
                    table_pad
                } else {
                    Pixels::ZERO
                };
                inner_bottom + metrics.callout_margin + metrics.callout_padding_y
            } else if callout_is_header[i] {
                // small breathing room between callout title bar and its first body line
                metrics.callout_padding_y * 0.45
            } else if image_height.is_some() || card_height.is_some() {
                metrics.image_padding
            } else if table.is_some() {
                table_pad
            } else if is_code_end {
                metrics.code_margin + metrics.code_padding_y
            } else {
                Pixels::ZERO
            };
            line.table_handle_band = if line.table.as_ref().is_some_and(|table| table.header)
                && line
                    .display
                    .as_ref()
                    .and_then(|d| d.block.callout.as_ref())
                    .is_none()
                && blocks
                    .binary_search_by_key(&line.start, |block| block.range.start)
                    .is_ok_and(|index| {
                        blocks[index].kind == diana_core::block_edit::BlockKind::Table
                    }) {
                px(BlockMetrics::TABLE_HANDLE_BAND)
            } else {
                Pixels::ZERO
            };
            line.pad_top += line.table_handle_band;
            if diagram_start && line.diagram_start.is_some() {
                // Keep the switcher above a rendered image, where it would cover the diagram.
                line.pad_top += px(DIAGRAM_SWITCHER_HEIGHT + DIAGRAM_SWITCHER_INSET);
            } else if code_start
                && line.code == CodeLine::HiddenFence
                && (diagram_start
                    || line
                        .display
                        .as_ref()
                        .is_some_and(|d| d.block.code_label.is_some()))
            {
                // The hidden opening fence carries the language label or diagram switcher
                // alongside the copy control. Unlabeled plain code blocks keep symmetric
                // top/bottom padding and float the copy button on hover.
                line.pad_top = line
                    .pad_top
                    .max(line.outer_top + px(BLOCK_CONTROL_INSET + BLOCK_CONTROL_SIZE));
            }
            if let Some(slot) = &line.diagram_preview {
                line.pad_bottom += slot.height + metrics.image_padding * 2.0;
            }
            let control_row_height = if callout_is_header[i] {
                px(BLOCK_CONTROL_SIZE)
            } else if code_start && line.code != CodeLine::HiddenFence {
                line.outer_top + px(BLOCK_CONTROL_INSET + BLOCK_CONTROL_SIZE) - line.pad_top
            } else if diagram_start && line.diagram_start.is_none() && !code_start {
                px(DIAGRAM_SWITCHER_INSET + DIAGRAM_SWITCHER_HEIGHT) - line.pad_top
            } else {
                Pixels::ZERO
            };
            let rows_height = rows_height.max(control_row_height);
            line.height = rows_height + line.pad_top + line.pad_bottom;
            line.y = y;
            y += line.height;
        }
        self.total_height = y;
        if typography.list_style == ListStyle::DiamondGuides
            && let Some(spans) = input.spans
        {
            self.list_guides = self.find_list_guides(spans, input.text);
        }
        self.code_boxes = self.find_code_boxes(metrics);
        self.callout_boxes = self.find_callout_boxes(metrics);
        self.diagram_boxes = self.find_diagram_boxes();
        self.card_boxes = self.find_card_boxes();
        self.block_boxes = blocks
            .iter()
            .enumerate()
            .filter_map(|(index, block)| {
                let first = self.line_for_index(block.range.start)?;
                let last = self.line_for_index(block.range.end - 1)?;
                let is_list_item = block.kind == diana_core::block_edit::BlockKind::List;
                let line_start = self.lines[first].start;
                let line_end = line_start + self.lines[first].len;
                let list_indent = input
                    .spans
                    .map(|spans| {
                        spans
                            .iter()
                            .filter_map(|s| match s.kind {
                                SpanKind::ListItem { depth, .. }
                                    if s.range.start <= line_start && line_end <= s.range.end =>
                                {
                                    Some(depth + 1)
                                }
                                _ => None,
                            })
                            .max()
                            .unwrap_or(0)
                    })
                    .unwrap_or(0);
                let list_text_x = if list_indent > 0 {
                    let callout_x = if callout_starts[first].is_some() {
                        metrics.callout_padding_x
                    } else {
                        Pixels::ZERO
                    };
                    callout_x
                        + metrics.quote_indent * f32::from(self.lines[first].quote)
                        + metrics.indent_per_level * f32::from(list_indent - 1)
                        + metrics.gutter_width
                } else {
                    Pixels::ZERO
                };
                Some(BlockBox {
                    index,
                    top: self.lines[first].y,
                    bottom: self.lines[last].y + self.lines[last].height,
                    first,
                    last,
                    is_list_item,
                    list_indent,
                    list_text_x,
                })
            })
            .collect();
        self.table_boxes = self
            .block_boxes
            .iter()
            .filter_map(|block| {
                let first = &self.lines[block.first];
                if first.table_handle_band == Pixels::ZERO {
                    return None;
                }
                let mut left = Pixels::ZERO;
                let columns = first
                    .table
                    .as_ref()?
                    .columns
                    .iter()
                    .map(|&width| {
                        let range = (left, left + width);
                        left += width;
                        range
                    })
                    .collect();
                let rows = self.lines[block.first..=block.last]
                    .iter()
                    .filter(|line| line.table.as_ref().is_some_and(|table| !table.delimiter))
                    .map(|line| (line.y + line.table_handle_band, line.y + line.height))
                    .collect();
                Some(TableBox {
                    start: first.start,
                    band_top: first.y,
                    rows,
                    columns,
                })
            })
            .collect();
        self
    }

    fn find_list_guides(&self, spans: &[Span], text: &str) -> Vec<ListGuide> {
        let delimiter = |item: &Span| {
            text.get(item.markers.first()?.range.clone())?
                .trim_start()
                .chars()
                .next()
        };
        let items: Vec<_> = spans
            .iter()
            .filter_map(|span| match span.kind {
                SpanKind::ListItem { ordered, depth } => Some((span, ordered, depth)),
                _ => None,
            })
            .collect();
        items
            .windows(2)
            .filter_map(|pair| {
                let (parent, ordered, depth) = pair[0];
                let (child, _, child_depth) = pair[1];
                if ordered || child_depth <= depth || child.range.start >= parent.range.end {
                    return None;
                }
                let first = self.line_for_index(parent.range.start)?;
                let first_line = &self.lines[first];
                let indent = first_line.diamond_indent()?;
                if first_line.callout_folded {
                    return None;
                }
                let mut last = self.line_for_index(parent.range.end - 1)?;
                while last > first && self.lines[last].len == 0 {
                    last -= 1;
                }
                let sibling =
                    items.partition_point(|(item, _, _)| item.range.start < parent.range.end);
                let next = items
                    .get(sibling)
                    .and_then(|(item, ordered, sibling_depth)| {
                        let index = self.line_for_index(item.range.start)?;
                        let line = &self.lines[index];
                        (!ordered
                            && *sibling_depth == depth
                            && delimiter(item) == delimiter(parent)
                            && text
                                .get(parent.range.end..item.range.start)?
                                .trim()
                                .is_empty()
                            && line.x == first_line.x
                            && line.diamond_indent() == Some(indent)
                            && !line.callout_folded)
                            .then_some(index)
                    });
                (last > first).then_some(ListGuide {
                    first,
                    last: next.unwrap_or(last),
                    ends_at_marker: next.is_some(),
                })
            })
            .collect()
    }
}
