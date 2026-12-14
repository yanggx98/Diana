use super::*;

impl LayoutCache {
    /// Lays out every run of table rows: shapes their cells and sizes the columns. A table
    /// with too many rows goes back to showing its source.
    pub(super) fn layout_tables(
        &mut self,
        lines: &mut [LineLayout],
        input: &LayoutInput,
        window: &mut Window,
        cx: &gpui::App,
    ) {
        let setup = input.setup;
        let metrics = setup.block_metrics();
        let is_table = |l: &LineLayout| {
            l.display
                .as_deref()
                .is_some_and(|d| d.block.table.is_some())
        };
        let mut i = 0;
        while i < lines.len() {
            if !is_table(&lines[i]) {
                i += 1;
                continue;
            }
            let mut j = i;
            while j < lines.len() && is_table(&lines[j]) {
                j += 1;
            }
            if j - i > MAX_TABLE_ROWS {
                for line in &mut lines[i..j] {
                    let raw = &input.text[line.start..line.start + line.len];
                    line.display = None;
                    line.shaped = None;
                    line.height = estimate_height(raw, None, line.wrap_width, setup);
                }
            } else {
                self.shape_table(&mut lines[i..j], input, &metrics, window, cx);
            }
            i = j;
        }
    }

    fn shape_table(
        &mut self,
        rows: &mut [LineLayout],
        input: &LayoutInput,
        metrics: &BlockMetrics,
        window: &mut Window,
        cx: &gpui::App,
    ) {
        let setup = input.setup;
        // cells never wrap; a wide table is clipped at the editor's edge
        let no_wrap = px(100_000.0);
        let style_key = setup.key(no_wrap);
        let aligns: Vec<Align> = rows
            .iter()
            .find(|l| {
                l.display
                    .as_deref()
                    .and_then(|d| d.block.table.as_ref())
                    .is_some_and(|t| t.delimiter)
            })
            .and_then(|l| {
                input
                    .spans?
                    .iter()
                    .find(|s| s.kind == SpanKind::TableDelimiter && s.range.start == l.start)
            })
            .map(|s| table_alignments(input.text, s))
            .unwrap_or_default();

        let mut shaped_rows: Vec<Vec<CellLayout>> = Vec::with_capacity(rows.len());
        for line in rows.iter() {
            let Some(table) = line.display.as_deref().and_then(|d| d.block.table.as_ref()) else {
                shaped_rows.push(Vec::new());
                continue;
            };
            let mut cells = Vec::with_capacity(table.cells.len());
            for (cell, range) in table.cells.iter().zip(&table.ranges) {
                let cell_start = line.start + range.start;
                let shaped = match local_marked(input.marked, cell_start, range.len()) {
                    Some(marked) => shape("", Some(cell), Some(marked), no_wrap, setup, window, cx),
                    None => self.cached("", Some(cell), style_key, no_wrap, setup, window, cx),
                };
                cells.push(CellLayout {
                    width: shaped.width(),
                    shaped,
                    display: Rc::new(cell.clone()),
                    source_start: cell_start,
                    source_len: range.len(),
                    x: Pixels::ZERO,
                });
            }
            shaped_rows.push(cells);
        }
        let first_block = rows
            .first()
            .and_then(|l| l.display.as_deref())
            .map(|d| &d.block);
        let in_callout = first_block.is_some_and(|b| b.callout.is_some());
        let table_left = if in_callout {
            metrics.callout_padding_x
                + metrics.quote_indent * f32::from(first_block.map_or(0, |b| b.quote))
        } else {
            Pixels::ZERO
        };
        let table_right = if in_callout {
            metrics.callout_padding_x
        } else {
            Pixels::ZERO
        };
        let available_width = (input.width - table_left - table_right).max(px(40.0));
        let widths: Vec<Vec<Pixels>> = shaped_rows
            .iter()
            .map(|r| r.iter().map(|c| c.width).collect())
            .collect();
        let natural_columns = column_widths(&widths, metrics.table_cell_padding);
        let natural: Pixels = natural_columns.iter().fold(Pixels::ZERO, |a, w| a + *w);
        let columns = fit_columns(natural_columns, available_width, metrics.table_cell_padding);
        if natural > available_width && available_width > Pixels::ZERO {
            for cells in &mut shaped_rows {
                for (c, cell) in cells.iter_mut().enumerate() {
                    let wrap = (columns[c] - metrics.table_cell_padding * 2.0).max(px(1.0));
                    if cell.width > wrap {
                        let shaped =
                            match local_marked(input.marked, cell.source_start, cell.source_len) {
                                Some(marked) => shape(
                                    "",
                                    Some(&cell.display),
                                    Some(marked),
                                    wrap,
                                    setup,
                                    window,
                                    cx,
                                ),
                                None => self.cached(
                                    "",
                                    Some(&cell.display),
                                    setup.key(wrap),
                                    wrap,
                                    setup,
                                    window,
                                    cx,
                                ),
                            };
                        cell.width = shaped.width();
                        cell.shaped = shaped;
                    }
                }
            }
        }
        let columns = Rc::new(columns);
        let mut starts = Vec::with_capacity(columns.len());
        let mut at = table_left;
        for w in columns.iter() {
            starts.push(at);
            at += *w;
        }
        for (line, mut cells) in rows.iter_mut().zip(shaped_rows) {
            for (c, cell) in cells.iter_mut().enumerate() {
                let align = aligns.get(c).copied().unwrap_or(Align::Left);
                cell.x = text_x(
                    align,
                    starts[c],
                    columns[c],
                    cell.width,
                    metrics.table_cell_padding,
                );
            }
            let table = line.display.as_deref().and_then(|d| d.block.table.as_ref());
            line.table = table.map(|t| TableGeom {
                header: t.header,
                delimiter: t.delimiter,
                left: table_left,
                columns: columns.clone(),
            });
            line.cells = cells;
            // the line's own text is empty; the cells are what is drawn
            line.shaped = Some(Rc::new(WrappedLine::default()));
        }
    }
}
