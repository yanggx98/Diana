use super::*;

impl EditorLayout {
    pub fn table_at(&self, point: Point<Pixels>) -> Option<&TableBox> {
        let index = self
            .table_boxes
            .partition_point(|table| table.bottom() <= point.y);
        self.table_boxes
            .get(index)
            .filter(|table| table.contains(point))
    }

    pub fn table_starting_at(&self, start: usize) -> Option<&TableBox> {
        let index = self
            .table_boxes
            .binary_search_by_key(&start, |table| table.start)
            .ok()?;
        self.table_boxes.get(index)
    }

    pub fn block_at(&self, y: Pixels) -> Option<&BlockBox> {
        let index = self.block_boxes.partition_point(|block| block.bottom <= y);
        self.block_boxes.get(index).filter(|block| block.top <= y)
    }

    /// Visual line range and vertical bounds `(first, last, top, bottom)` for block `index`,
    /// expanding a callout header to cover the entire callout card (header + body).
    pub(in crate::editor) fn block_visual_span(
        &self,
        index: usize,
    ) -> Option<(usize, usize, Pixels, Pixels)> {
        let block = self.block_boxes.iter().find(|b| b.index == index)?;
        if let Some(c) = self.callout_boxes.iter().find(|c| c.first == block.first) {
            let bottom = if c.folded {
                let header = &self.lines[c.first];
                header.y + header.height
            } else {
                let last_line = &self.lines[c.last];
                (last_line.y + last_line.height).max(c.bottom)
            };
            Some((c.first, c.last, block.top, bottom))
        } else {
            Some((block.first, block.last, block.top, block.bottom))
        }
    }

    /// Returns the callout enclosing `block` when `block` is a child inside a callout (not its
    /// header).
    pub(in crate::editor) fn enclosing_callout(&self, block: &BlockBox) -> Option<&CalloutBox> {
        self.callout_boxes
            .iter()
            .find(|c| c.first < block.first && block.last <= c.last)
    }

    /// Resolves the explicit [`diana_core::block_edit::DropTarget`] for a block drag at content
    /// coordinate `y` (top-level / callout hit test with `x = 0`).
    #[cfg(test)]
    pub fn hit_drop_target(
        &self,
        y: Pixels,
        from: usize,
        protect_front: bool,
    ) -> Option<diana_core::block_edit::DropTarget> {
        self.hit_drop_target_at(point(Pixels::ZERO, y), from, protect_front)
    }

    /// Resolves the explicit [`diana_core::block_edit::DropTarget`] for a block drag at content
    /// coordinate `local`. Dragging horizontally into a list item's content column (`local.x >=
    /// list_line.x`) nests the block inside that list item.
    pub fn hit_drop_target_at(
        &self,
        local: Point<Pixels>,
        from: usize,
        protect_front: bool,
    ) -> Option<diana_core::block_edit::DropTarget> {
        use diana_core::block_edit::DropTarget;
        let y = local.y;
        let moving = self.block_boxes.get(from)?;
        let moving_callout = self.callout_boxes.iter().any(|c| c.first == moving.first);
        let min_top_level = usize::from(protect_front);

        // Helper: find the deepest enclosing list item above `before` (inside the same callout
        // scope, if any) whose content column `list_text_x <= local.x`.
        let nested_list_target = |before: usize, min_idx: usize| -> Option<DropTarget> {
            if moving_callout || local.x <= Pixels::ZERO {
                return None;
            }
            let above = (min_idx..before).rev().find(|&idx| idx != from)?;
            let above_box = self.block_boxes.get(above)?;
            if above_box.list_indent == 0 && !above_box.is_list_item {
                return None;
            }
            // Collect the chain of ancestor list items from deepest to shallowest.
            let mut max_depth = u8::MAX;
            let mut candidates: Vec<(usize, Pixels)> = Vec::new();
            let mut idx = above;
            loop {
                if idx != from
                    && let Some(b) = self.block_boxes.get(idx)
                {
                    let is_callout = self.callout_boxes.iter().any(|c| c.first == b.first);
                    if is_callout {
                        break;
                    }
                    if b.list_indent == 0 && !b.is_list_item {
                        break;
                    }
                    if b.is_list_item && b.list_indent < max_depth {
                        candidates.push((idx, b.list_text_x));
                        max_depth = b.list_indent;
                        if b.list_indent <= 1 {
                            break;
                        }
                    }
                }
                if idx == min_idx {
                    break;
                }
                idx -= 1;
            }
            candidates
                .into_iter()
                .find(|&(_, text_x)| text_x > Pixels::ZERO && local.x >= text_x)
                .map(|(list_item, _)| DropTarget::InsideList { list_item, before })
        };

        // 1. Inside an unfolded callout card (unless dragging another callout).
        if !moving_callout
            && let Some(c) = self
                .callout_boxes
                .iter()
                .find(|c| !c.folded && c.top <= y && y <= c.bottom)
            && let Some(callout_idx) = self.block_boxes.iter().position(|b| b.first == c.first)
        {
            let top_edge_zone = c.top + (c.header_bottom - c.top) * 0.35;
            if y < top_edge_zone {
                return Some(DropTarget::TopLevel {
                    before: callout_idx.max(min_top_level),
                });
            }
            let mut group_end = callout_idx + 1;
            while group_end < self.block_boxes.len() && self.block_boxes[group_end].last <= c.last {
                group_end += 1;
            }
            let children = &self.block_boxes[callout_idx + 1..group_end];
            let offset = children.partition_point(|b| (b.top + b.bottom) * 0.5 < y);
            let before = callout_idx + 1 + offset;
            if let Some(target) = nested_list_target(before, callout_idx + 1) {
                return Some(target);
            }
            return Some(DropTarget::InsideCallout {
                callout: callout_idx,
                before,
            });
        }

        // 2. Top-level slot: each callout counts as one unit spanning its full card height.
        let mut i = 0;
        while i < self.block_boxes.len() {
            let b = &self.block_boxes[i];
            if let Some(c) = self.callout_boxes.iter().find(|c| c.first == b.first) {
                let mut group_end = i + 1;
                while group_end < self.block_boxes.len()
                    && self.block_boxes[group_end].last <= c.last
                {
                    group_end += 1;
                }
                if (c.top + c.bottom) * 0.5 >= y {
                    let before = i.max(min_top_level);
                    return Some(
                        nested_list_target(before, min_top_level)
                            .unwrap_or(DropTarget::TopLevel { before }),
                    );
                }
                i = group_end;
            } else {
                if (b.top + b.bottom) * 0.5 >= y {
                    let before = i.max(min_top_level);
                    return Some(
                        nested_list_target(before, min_top_level)
                            .unwrap_or(DropTarget::TopLevel { before }),
                    );
                }
                i += 1;
            }
        }
        let before = self.block_boxes.len().max(min_top_level);
        Some(nested_list_target(before, min_top_level).unwrap_or(DropTarget::TopLevel { before }))
    }

    /// Returns `(callout_start_byte, first_line_to_shift)` when `target` drops inside a callout,
    /// so the callout container can smoothly expand to welcome the dragged block.
    pub(in crate::editor) fn callout_expand_anchor(
        &self,
        target: diana_core::block_edit::DropTarget,
    ) -> Option<(usize, usize)> {
        let diana_core::block_edit::DropTarget::InsideCallout { callout, before } = target else {
            return None;
        };
        let header = self.block_boxes.get(callout)?;
        let c = self
            .callout_boxes
            .iter()
            .find(|c| c.first == header.first)?;
        let mut group_end = callout + 1;
        while group_end < self.block_boxes.len() && self.block_boxes[group_end].last <= c.last {
            group_end += 1;
        }
        let shift_from = if before < group_end {
            self.block_boxes[before].first
        } else {
            c.last + 1
        };
        Some((c.start, shift_from))
    }

    /// Visual geometry for the drop indicator line of `target` in content coordinates.
    /// `callout_expand` is the current smooth expansion height of the target callout (`0` when
    /// not expanded).
    pub(in crate::editor) fn drop_indicator(
        &self,
        target: diana_core::block_edit::DropTarget,
        width: Pixels,
        metrics: &BlockMetrics,
        callout_expand: Pixels,
    ) -> Option<DropIndicator> {
        use diana_core::block_edit::DropTarget;
        match target {
            DropTarget::InsideCallout { callout, before } => {
                let header = self.block_boxes.get(callout)?;
                let c = self
                    .callout_boxes
                    .iter()
                    .find(|c| c.first == header.first)?;
                let mut group_end = callout + 1;
                while group_end < self.block_boxes.len()
                    && self.block_boxes[group_end].last <= c.last
                {
                    group_end += 1;
                }
                let y = if callout + 1 == group_end {
                    (c.header_bottom + c.bottom + callout_expand) * 0.5
                } else if before <= callout + 1 {
                    let first_child = &self.block_boxes[callout + 1];
                    (c.header_bottom + first_child.top + callout_expand) * 0.5
                } else if before >= group_end {
                    c.bottom + callout_expand * 0.5 - metrics.callout_padding_y * 0.5
                } else {
                    let prev = &self.block_boxes[before - 1];
                    let next = &self.block_boxes[before];
                    (prev.bottom + next.top + callout_expand) * 0.5
                };
                let left = metrics.callout_padding_x;
                let right = (width - metrics.callout_padding_x).max(left + px(20.0));
                Some(DropIndicator {
                    y,
                    left,
                    right,
                    highlight_callout: Some(c.start),
                })
            }
            DropTarget::InsideList { list_item, before } => {
                let prev_bottom = before.checked_sub(1).and_then(|idx| {
                    let prev = self.block_boxes.get(idx)?;
                    let callout_bottom = self
                        .callout_boxes
                        .iter()
                        .find(|c| c.first <= prev.first && prev.last <= c.last)
                        .map(|c| c.bottom);
                    Some(callout_bottom.unwrap_or(prev.bottom))
                });
                let next_top = self.block_boxes.get(before).map(|next| {
                    self.callout_boxes
                        .iter()
                        .find(|c| c.first == next.first)
                        .map_or(next.top, |c| c.top)
                });
                let y = match (prev_bottom, next_top) {
                    (Some(pb), Some(nt)) => (pb + nt) * 0.5,
                    (None, Some(nt)) => (nt - px(4.0)).max(px(1.0)),
                    (Some(pb), None) => pb + px(4.0),
                    (None, None) => px(2.0),
                };
                let parent_block = self.block_boxes.get(list_item)?;
                let enclosing = self.enclosing_callout(parent_block);
                let left = parent_block.list_text_x;
                let right = match enclosing {
                    Some(_) => (width - metrics.callout_padding_x).max(left + px(20.0)),
                    None => width,
                };
                Some(DropIndicator {
                    y,
                    left,
                    right,
                    highlight_callout: enclosing.map(|c| c.start),
                })
            }
            DropTarget::TopLevel { before } => {
                let prev_bottom = before.checked_sub(1).and_then(|idx| {
                    let prev = self.block_boxes.get(idx)?;
                    let callout_bottom = self
                        .callout_boxes
                        .iter()
                        .find(|c| c.first <= prev.first && prev.last <= c.last)
                        .map(|c| c.bottom);
                    Some(callout_bottom.unwrap_or(prev.bottom))
                });
                let next_top = self.block_boxes.get(before).map(|next| {
                    self.callout_boxes
                        .iter()
                        .find(|c| c.first == next.first)
                        .map_or(next.top, |c| c.top)
                });
                let y = match (prev_bottom, next_top) {
                    (Some(pb), Some(nt)) => (pb + nt) * 0.5,
                    (None, Some(nt)) => (nt - px(4.0)).max(px(1.0)),
                    (Some(pb), None) => pb + px(4.0),
                    (None, None) => px(2.0),
                };
                // Align the indicator left edge to nested list indentation when dropping inside
                // an indented list level.
                let list_indent = |idx: usize| -> Pixels {
                    let Some(block) = self.block_boxes.get(idx) else {
                        return Pixels::ZERO;
                    };
                    let Some(line) = self.lines.get(block.first) else {
                        return Pixels::ZERO;
                    };
                    let is_list = line
                        .display
                        .as_ref()
                        .is_some_and(|d| d.block.gutter.is_some());
                    if is_list && line.x > metrics.gutter_width {
                        (line.x - metrics.gutter_width).max(Pixels::ZERO)
                    } else {
                        Pixels::ZERO
                    }
                };
                let next_indent = list_indent(before);
                let prev_indent = before.checked_sub(1).map_or(Pixels::ZERO, list_indent);
                let left = if next_indent > Pixels::ZERO {
                    next_indent
                } else if prev_indent > Pixels::ZERO && self.block_boxes.get(before).is_some() {
                    prev_indent.min(next_indent)
                } else {
                    Pixels::ZERO
                };
                Some(DropIndicator {
                    y,
                    left,
                    right: width,
                    highlight_callout: None,
                })
            }
        }
    }

    pub(in crate::editor) fn drag_geometry(
        &self,
        source: crate::editor::Handle,
        width: Pixels,
    ) -> Option<DragGeometry> {
        use crate::editor::{Handle, TableHandle};
        match source {
            Handle::Block(from) => {
                let block = self.block_boxes.get(from)?;
                // Dragging a callout's header lifts the entire callout card (header + all body
                // blocks) as one unit.
                let callout = self.callout_boxes.iter().find(|c| c.first == block.first);
                let (group_len, top, bottom, first, last) = match callout {
                    Some(c) => {
                        let mut end = from + 1;
                        while end < self.block_boxes.len() && self.block_boxes[end].last <= c.last {
                            end += 1;
                        }
                        let last_line = &self.lines[c.last];
                        let bottom =
                            (last_line.y + last_line.height).max(self.block_boxes[end - 1].bottom);
                        (end - from, block.top, bottom, c.first, c.last)
                    }
                    None => (1, block.top, block.bottom, block.first, block.last),
                };
                let height = bottom - top;
                let gap = self.block_boxes.get(from + group_len).map_or_else(
                    || {
                        from.checked_sub(1)
                            .map_or(Pixels::ZERO, |i| top - self.block_boxes[i].bottom)
                    },
                    |next| next.top - bottom,
                );
                Some(DragGeometry {
                    from,
                    group_len,
                    count: self.block_boxes.len(),
                    extent: height + gap.max(Pixels::ZERO),
                    bounds: Bounds::new(point(Pixels::ZERO, top), size(width, height)),
                    first,
                    last,
                })
            }
            Handle::Table(start, handle) => {
                let table = self.table_starting_at(start)?;
                let header = self.line_for_index(start)?;
                let (from, count, extent, bounds, first, last) = match handle {
                    TableHandle::Row(row) => {
                        let &(top, bottom) = table.rows.get(row)?;
                        let height = bottom - top;
                        let line = header + row + 1; // skip the delimiter
                        (
                            row,
                            table.rows.len(),
                            height,
                            Bounds::new(point(Pixels::ZERO, top), size(table.right(), height)),
                            line,
                            line,
                        )
                    }
                    TableHandle::Column(column) => {
                        let &(left, right) = table.columns.get(column)?;
                        let width = right - left;
                        (
                            column,
                            table.columns.len(),
                            width,
                            Bounds::new(
                                point(left, table.top()),
                                size(width, table.bottom() - table.top()),
                            ),
                            header,
                            header + table.rows.len(),
                        )
                    }
                };
                Some(DragGeometry {
                    from,
                    group_len: 1,
                    count,
                    extent,
                    bounds,
                    first,
                    last,
                })
            }
        }
    }

    /// Vertical `(top, bottom)` band of a block's drag/menu handle in content coordinates,
    /// aligned with the first line of text (past any top padding such as heading spacing).
    pub fn handle_band(&self, block: &BlockBox) -> (Pixels, Pixels) {
        let Some(line) = self.lines[block.first..=block.last]
            .iter()
            .find(|line| line.height > Pixels::ZERO)
        else {
            return (block.top, block.top + self.line_height);
        };
        if line.code == CodeLine::HiddenFence {
            let top = line.y + px(6.0);
            return (top, top + self.line_height.max(px(16.0)));
        }
        let top = line.y + line.pad_top;
        let h = if line.image.is_some() {
            self.line_height.max(px(16.0))
        } else {
            line.line_height.max(px(12.0))
        };
        (top, top + h)
    }
}
