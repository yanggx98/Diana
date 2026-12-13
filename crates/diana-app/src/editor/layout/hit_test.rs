use super::*;

impl EditorLayout {
    pub(crate) fn line_for_index(&self, index: usize) -> Option<usize> {
        if self.lines.is_empty() {
            return None;
        }
        Some(
            self.lines
                .partition_point(|l| l.start <= index)
                .saturating_sub(1),
        )
    }

    /// Row height of the line holding source offset `index`.
    pub fn line_height_at(&self, index: usize) -> Pixels {
        self.line_for_index(index).map_or(self.line_height, |i| {
            let line = &self.lines[i];
            let content = line.height - line.pad_top - line.pad_bottom;
            if content > Pixels::ZERO {
                line.line_height.min(content)
            } else {
                line.line_height
            }
        })
    }

    /// Top-left of the caret slot for source offset `index`.
    pub fn position_for_index(&self, index: usize) -> Point<Pixels> {
        let Some(i) = self.line_for_index(index) else {
            return point(Pixels::ZERO, Pixels::ZERO);
        };
        let line = &self.lines[i];
        if line.table.is_some() {
            let Some((cell, local)) = line.cell_for_index(index) else {
                return point(line.x, line.y + line.pad_top); // the delimiter row
            };
            let shown = cell.display.display_from_source(local);
            let at = cell
                .shaped
                .position_for_index(shown, line.line_height)
                .unwrap_or_default();
            return point(cell.x + at.x, line.y + line.pad_top + at.y);
        }
        let local = index.saturating_sub(line.start).min(line.len);
        let shown = line
            .display
            .as_ref()
            .map_or(local, |d| d.display_from_source(local));
        let at = line
            .shaped
            .as_ref()
            .and_then(|s| s.position_for_index(shown, line.line_height))
            .unwrap_or_default();
        point(at.x + line.x, at.y + line.y + line.pad_top)
    }

    /// Closest source offset to a content-space point (clamped to the text).
    pub fn index_for_position(&self, pt: Point<Pixels>) -> usize {
        if self.lines.is_empty() {
            return 0;
        }
        let y = pt.y.max(Pixels::ZERO);
        let i = self.lines.partition_point(|l| l.y <= y).saturating_sub(1);
        let line = &self.lines[i];
        if line.front_matter_hidden {
            return line.start + line.len;
        }
        if let Some(start) = line.diagram_start {
            return start;
        }
        if let Some(table) = &line.table {
            // the thin delimiter row has no cells: use the row nearest to the point
            let line = if table.delimiter {
                let upper = y < line.y + line.height * 0.5;
                let neighbor = if upper { i.checked_sub(1) } else { Some(i + 1) };
                match neighbor.and_then(|j| self.lines.get(j)) {
                    Some(l) if l.table.as_ref().is_some_and(|t| !t.delimiter) => l,
                    _ => return line.start,
                }
            } else {
                line
            };
            let table = line.table.as_ref().unwrap_or(table);
            if line.cells.is_empty() {
                return line.start;
            }
            let column = column_at(&table.columns, (pt.x - table.left).max(Pixels::ZERO))
                .min(line.cells.len() - 1);
            let cell = &line.cells[column];
            let rows = (line.height - line.pad_top - line.pad_bottom).max(px(1.0));
            let local_y = (y - line.y - line.pad_top)
                .min(rows - px(1.0))
                .max(Pixels::ZERO);
            let shown = match cell
                .shaped
                .closest_index_for_position(point(pt.x - cell.x, local_y), line.line_height)
            {
                Ok(i) | Err(i) => i,
            };
            return cell.source_start + cell.display.source_from_display(shown);
        }
        let rows = (line.height - line.pad_top - line.pad_bottom).max(px(1.0));
        let local_y = (y - line.y - line.pad_top)
            .min(rows - px(1.0))
            .max(Pixels::ZERO);
        let shown =
            match line.shaped.as_ref().map(|s| {
                s.closest_index_for_position(point(pt.x - line.x, local_y), line.line_height)
            }) {
                Some(Ok(i) | Err(i)) => i,
                None => 0, // not shaped: far from the screen, the line start will do
            };
        let local = line
            .display
            .as_ref()
            .map_or(shown, |d| d.source_from_display(shown));
        line.start + local.min(line.len)
    }

    /// Source offset of the first line not hidden by rendered front matter.
    pub fn first_visible_offset(&self) -> usize {
        self.lines
            .iter()
            .find(|l| !l.front_matter_hidden)
            .map(|l| l.start)
            .unwrap_or_else(|| self.lines.last().map_or(0, |l| l.start + l.len))
    }

    /// The offset one display row above `index`, near horizontal position `x`.
    pub fn index_above(&self, index: usize, x: Pixels) -> usize {
        let at = self.position_for_index(index);
        if at.y <= Pixels::ZERO {
            return self.first_visible_offset();
        }
        // A table row, picture, or the first visual row of a line with top padding (e.g. a code
        // block) steps directly above the line's box so its padding never traps the caret.
        let above = match self.line_for_index(index).map(|i| &self.lines[i]) {
            Some(l)
                if l.table.is_some() || l.image.is_some() || at.y <= l.y + l.pad_top + px(0.5) =>
            {
                if l.y <= Pixels::ZERO {
                    return self.first_visible_offset();
                }
                l.y - px(1.0)
            }
            _ => at.y - px(1.0),
        };
        let y = self.past_delimiter(above.max(Pixels::ZERO), true);
        self.index_for_position(point(x, y))
    }

    /// The offset one display row below `index`, near horizontal position `x`.
    pub fn index_below(&self, index: usize, x: Pixels, text_len: usize) -> usize {
        let at = self.position_for_index(index);
        let row = self.line_height_at(index);
        if at.y + row >= self.total_height {
            return text_len;
        }
        // A table row, picture, or the last visual row of a line with bottom padding (e.g. a code
        // block) steps directly below the line's box so its padding never traps the caret.
        let below = match self.line_for_index(index).map(|i| &self.lines[i]) {
            Some(l)
                if l.table.is_some()
                    || l.image.is_some()
                    || at.y + row >= l.y + l.height - l.pad_bottom - px(0.5) =>
            {
                if l.y + l.height >= self.total_height {
                    return text_len;
                }
                l.y + l.height + px(1.0)
            }
            _ => at.y + row + px(1.0),
        };
        let y = self.past_delimiter(below, false);
        self.index_for_position(point(x, y))
    }

    /// When `index` is in the pipes, spaces or delimiter row of a table (not inside a cell's
    /// text), the nearest cell position in the direction of travel; `None` when it is fine.
    pub fn table_snap(&self, index: usize, right: bool) -> Option<usize> {
        let i = self.line_for_index(index)?;
        let line = &self.lines[i];
        line.table.as_ref()?;
        if line
            .cells
            .iter()
            .any(|c| (c.source_start..=c.source_start + c.source_len).contains(&index))
        {
            return None;
        }
        let row = |j: usize| self.lines.get(j).filter(|l| !l.cells.is_empty());
        let first = |l: &LineLayout| l.cells.first().map(|c| c.source_start);
        let last = |l: &LineLayout| l.cells.last().map(|c| c.source_start + c.source_len);
        if right {
            line.cells
                .iter()
                .map(|c| c.source_start)
                .find(|s| *s > index)
                .or_else(|| row(i + 1).and_then(first))
                .or_else(|| last(line))
        } else {
            line.cells
                .iter()
                .map(|c| c.source_start + c.source_len)
                .rev()
                .find(|e| *e < index)
                .or_else(|| i.checked_sub(1).and_then(row).and_then(last))
                .or_else(|| first(line))
        }
    }

    /// Whether source offset `index` is on a row of a rendered table.
    pub fn on_table(&self, index: usize) -> bool {
        self.line_for_index(index)
            .is_some_and(|i| self.lines[i].table.is_some())
    }

    /// Whether source offset `index` is on a row of a rendered table that has cells (not the
    /// delimiter row).
    pub fn on_table_cell(&self, index: usize) -> bool {
        self.line_for_index(index)
            .is_some_and(|i| self.lines[i].table.is_some() && !self.lines[i].cells.is_empty())
    }

    /// Source byte range of the table cell containing `index`, if `index` is on a table cell row.
    pub fn table_cell_range_at(&self, index: usize) -> Option<Range<usize>> {
        let i = self.line_for_index(index)?;
        let (cell, _) = self.lines[i].cell_for_index(index)?;
        Some(cell.source_start..cell.source_start + cell.source_len)
    }

    /// Where Tab (or Shift+Tab with `back`) takes the caret from `index` in a table: the start
    /// of the next (previous) cell, going on to the next (previous) row. `None` at the ends.
    pub fn table_tab(&self, index: usize, back: bool) -> Option<usize> {
        let i = self.line_for_index(index)?;
        let line = &self.lines[i];
        line.table.as_ref()?;
        let row = |j: usize| self.lines.get(j).filter(|l| !l.cells.is_empty());
        if back {
            line.cells
                .iter()
                .map(|c| c.source_start)
                .rev()
                .find(|s| *s < index)
                .or_else(|| {
                    // skip the delimiter row (it has no cells) going up
                    (0..i)
                        .rev()
                        .find_map(row)
                        .and_then(|l| l.cells.last().map(|c| c.source_start))
                })
        } else {
            line.cells
                .iter()
                .map(|c| c.source_start)
                .find(|s| *s > index)
                .or_else(|| {
                    (i + 1..self.lines.len())
                        .find_map(row)
                        .and_then(|l| l.cells.first().map(|c| c.source_start))
                })
        }
    }

    /// `y`, moved out of a table's delimiter row (which cannot hold the caret) in the
    /// direction of travel.
    fn past_delimiter(&self, y: Pixels, up: bool) -> Pixels {
        let Some(i) = self.line_for_y(y) else {
            return y;
        };
        let line = &self.lines[i];
        if line.table.as_ref().is_some_and(|t| t.delimiter) {
            if up {
                (line.y - px(1.0)).max(Pixels::ZERO)
            } else {
                line.y + line.height + px(1.0)
            }
        } else {
            y
        }
    }

    pub(in crate::editor) fn line_for_y(&self, y: Pixels) -> Option<usize> {
        if self.lines.is_empty() {
            return None;
        }
        Some(self.lines.partition_point(|l| l.y <= y).saturating_sub(1))
    }

    /// First and last offset of the display row holding `index`.
    pub fn row_range(&self, index: usize) -> Range<usize> {
        let at = self.position_for_index(index);
        let start = self.index_for_position(point(Pixels::ZERO, at.y));
        let end = self.index_for_position(point(Pixels::MAX, at.y));
        start..end
    }

    /// Highlight rectangles for the source range `start..end`; `width` fills the rows a
    /// selection runs through.
    pub fn selection_rects(&self, start: usize, end: usize, width: Pixels) -> Vec<Bounds<Pixels>> {
        if start >= end {
            return Vec::new();
        }
        let (Some(first), Some(last)) = (self.line_for_index(start), self.line_for_index(end))
        else {
            return Vec::new();
        };
        let (a, b) = (self.position_for_index(start), self.position_for_index(end));
        let mut rects = Vec::new();
        for line in &self.lines[first..=last] {
            if let Some(table_geom) = &line.table {
                // the part of every cell inside the selection
                for (c, cell) in line.cells.iter().enumerate() {
                    let from = start.max(cell.source_start);
                    let to = end.min(cell.source_start + cell.source_len);
                    if from >= to {
                        continue;
                    }
                    let pos = |offset: usize| {
                        let shown = cell.display.display_from_source(offset - cell.source_start);
                        cell.shaped
                            .position_for_index(shown, line.line_height)
                            .unwrap_or_default()
                    };
                    let (p0, p1) = (pos(from), pos(to));
                    let lh = line.line_height;
                    let col_right = table_geom.columns[..=c]
                        .iter()
                        .fold(table_geom.left, |acc, w| acc + *w);
                    if (p0.y - p1.y).abs() < px(0.5) {
                        rects.push(Bounds::new(
                            point(cell.x + p0.x, line.y + line.pad_top + p0.y),
                            size((p1.x - p0.x).max(px(2.0)), lh),
                        ));
                    } else {
                        let cell_end = col_right.max(cell.x + cell.width);
                        let rows = ((f32::from(p1.y - p0.y) / f32::from(lh).max(1.0)).round()
                            as usize)
                            + 1;
                        for row in 0..rows {
                            let y = line.y + line.pad_top + p0.y + lh * row as f32;
                            let left = if row == 0 { cell.x + p0.x } else { cell.x };
                            let right = if row + 1 == rows {
                                cell.x + p1.x
                            } else {
                                cell_end
                            };
                            rects.push(Bounds::new(
                                point(left, y),
                                size((right - left).max(px(2.0)), lh),
                            ));
                        }
                    }
                }
                continue;
            }
            let lh = line.line_height;
            let text_height = line.height - line.pad_top - line.pad_bottom;
            let rows = ((f32::from(text_height) / f32::from(lh).max(1.0)).round() as usize).max(1);
            let line_right = (line.x + line.wrap_width).min(width);
            for row in 0..rows {
                let y = line.y + line.pad_top + lh * row as f32;
                if y + lh <= a.y || y > b.y {
                    continue; // above the start or below the end
                }
                let is_start = a.y >= y && a.y < y + lh;
                let is_end = b.y >= y && b.y < y + lh;
                let x0 = if is_start { a.x } else { line.x };
                let x1 = if is_end { b.x } else { line_right };
                rects.push(Bounds::new(point(x0, y), size((x1 - x0).max(px(2.0)), lh)));
            }
        }
        rects
    }
}
