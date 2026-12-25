use super::layout::CardAction;
use super::*;
use gpui::{ClipboardItem, MouseUpEvent};

impl Editor {
    pub(super) fn blocks(&self) -> Option<Rc<Vec<Block>>> {
        let mut cache = self.blocks_cache.borrow_mut();
        let spans = self.spans()?;
        if let Some((version, blocks)) = cache.as_ref()
            && *version == self.version
        {
            return Some(blocks.clone());
        }
        let blocks = Rc::new(block_edit::blocks(self.doc.text(), &spans));
        *cache = Some((self.version, blocks.clone()));
        Some(blocks)
    }

    pub(super) fn handles_visible(&self) -> bool {
        self.live && self.marked_range.is_none() && self.drag.is_none()
    }

    pub(super) fn table_under_pointer(
        &self,
        position: Point<Pixels>,
    ) -> Option<(usize, Option<TableHandle>)> {
        if !self.handles_visible() {
            return None;
        }
        let bounds = self.last_bounds?;
        if self
            .scroll
            .as_ref()
            .is_some_and(|scroll| !scroll.bounds().contains(&position))
        {
            return None;
        }
        let local = position - bounds.origin;
        let table = self.layout.as_ref()?.table_at(local)?;
        Some((table.start, table.handle_at(local)))
    }

    pub(super) fn handle_under_pointer(&self, position: Point<Pixels>) -> Option<Handle> {
        if let Some((start, Some(handle))) = self.table_under_pointer(position) {
            return Some(Handle::Table(start, handle));
        }
        self.block_under_pointer(position)
            .and_then(|(index, on_handle)| on_handle.then_some(Handle::Block(index)))
    }

    /// Takes the table start, selected row or column, and window position of a handle click.
    pub fn take_table_handle_menu(&mut self) -> Option<(usize, TableHandle, Point<Pixels>)> {
        self.table_handle_menu_at.take()
    }

    /// Applies a table operation to the handle's row or column without moving the caret first.
    pub fn table_handle_op(
        &mut self,
        start: usize,
        handle: TableHandle,
        op: TableOp,
        cx: &mut Context<Self>,
    ) {
        let (row, column) = match handle {
            TableHandle::Row(row) => (row, 0),
            TableHandle::Column(column) => (0, column),
        };
        let pending_delete = (op == TableOp::DeleteTable)
            .then(|| {
                let layout = self.layout.as_ref()?;
                let table = layout.table_starting_at(start)?;
                let first = layout.line_for_index(table.start)?;
                let last = first + table.rows.len();
                let last = last.min(layout.lines.len().saturating_sub(1));
                self.capture_block_delete(first, last, first, table.top(), table.bottom(), cx)
            })
            .flatten();
        let prev_version = self.version;
        self.edit_block(cx, |text, spans| {
            table_edit::apply_at_cell(text, spans, start, row, column, op)
        });
        if self.version != prev_version {
            self.install_block_delete(pending_delete);
        }
    }

    pub(super) fn block_under_pointer(&self, position: Point<Pixels>) -> Option<(usize, bool)> {
        if !self.handles_visible() {
            return None;
        }
        let bounds = self.last_bounds?;
        if self
            .scroll
            .as_ref()
            .is_some_and(|scroll| !scroll.bounds().contains(&position))
        {
            return None;
        }
        let local = position - bounds.origin;
        if local.x < -px(BlockMetrics::HANDLE_WIDTH) || local.x >= bounds.size.width {
            return None;
        }
        let layout = self.layout.as_ref()?;
        let block = layout.block_at(local.y)?;
        if self.blocks()?.get(block.index)?.kind == BlockKind::FrontMatter {
            return None;
        }
        let (h_top, h_bottom) = layout.handle_band(block);
        let on_handle = local.x < Pixels::ZERO && local.y >= h_top && local.y < h_bottom;
        (local.x >= Pixels::ZERO || on_handle).then_some((block.index, on_handle))
    }

    /// Highlights (or clears the highlight of) a top-level block while its handle menu is open.
    pub fn set_highlighted_block(&mut self, block: Option<usize>, cx: &mut Context<Self>) {
        if self.highlighted_block != block {
            self.highlighted_block = block;
            cx.notify();
        }
    }

    /// Takes the block index and window position of a handle click.
    pub fn take_block_menu(&mut self) -> Option<(usize, Point<Pixels>)> {
        self.block_menu_at.take()
    }

    /// Which directions a block can move from its current position.
    pub fn block_moves(&self, index: usize) -> (bool, bool) {
        let Some(blocks) = self.blocks() else {
            return (false, false);
        };
        if blocks
            .get(index)
            .is_none_or(|block| block.kind == BlockKind::FrontMatter)
        {
            return (false, false);
        }
        let up = index
            .checked_sub(1)
            .is_some_and(|i| blocks[i].kind != BlockKind::FrontMatter);
        (up, index + 1 < blocks.len())
    }

    /// Menu commands use the same group boundaries as keyboard moves.
    pub fn move_block(&mut self, index: usize, down: bool, cx: &mut Context<Self>) {
        if let Some(start) = self
            .blocks()
            .and_then(|bs| bs.get(index).map(|b| b.range.start))
        {
            let operation = if down {
                block_edit::move_block_down
            } else {
                block_edit::move_block_up
            };
            self.edit_block(cx, |text, spans| operation(text, spans, start));
        }
    }

    /// Moves a block to an explicit [`block_edit::DropTarget`] as one undo step.
    pub fn move_block_to(
        &mut self,
        from: usize,
        target: block_edit::DropTarget,
        cx: &mut Context<Self>,
    ) {
        if self.marked_range.is_none()
            && let Some(spans) = self.spans()
            && self
                .doc
                .drop_block(&spans, from, target, std::time::Instant::now())
        {
            self.changed(cx);
        }
    }

    /// Puts a block's Markdown on the clipboard (without its trailing line break).
    pub fn copy_block(&mut self, index: usize, cx: &mut Context<Self>) -> bool {
        let Some(range) = self
            .blocks()
            .and_then(|blocks| blocks.get(index).map(|block| block.range.clone()))
        else {
            return false;
        };
        let Some(text) = self.doc.text().get(range) else {
            return false;
        };
        cx.write_to_clipboard(ClipboardItem::new_string(
            text.trim_end_matches('\n').to_owned(),
        ));
        true
    }

    /// Whether top-level block `index` can be converted via "Turn into".
    pub fn block_can_turn_into(&self, index: usize) -> bool {
        self.blocks()
            .and_then(|blocks| blocks.get(index).map(|b| block_edit::can_turn_into(b.kind)))
            .unwrap_or(false)
    }

    /// Window-coordinate `(top, bottom)` of top-level block `index`, if currently laid out.
    pub fn block_vertical_bounds(&self, index: usize) -> Option<(Pixels, Pixels)> {
        let bounds = self.last_bounds?;
        let layout = self.layout.as_ref()?;
        let (_, _, top, bottom) = layout.block_visual_span(index)?;
        Some((bounds.origin.y + top, bounds.origin.y + bottom))
    }

    /// Converts top-level block `index` into `target` as one undo step.
    pub fn turn_block_into(
        &mut self,
        index: usize,
        target: block_edit::TurnInto,
        cx: &mut Context<Self>,
    ) {
        self.edit_block(cx, |text, spans| {
            block_edit::turn_into(text, spans, index, target)
        });
    }

    /// Deletes a block as one undo step.
    pub fn delete_block(&mut self, index: usize, cx: &mut Context<Self>) {
        let pending_delete = self.layout.as_ref().and_then(|layout| {
            let (first, last, span_top, span_bottom) = layout.block_visual_span(index)?;
            let top = layout
                .lines
                .get(first)
                .map_or(span_top, |l| l.y.min(span_top));
            let bottom = layout
                .lines
                .get(last)
                .map_or(span_bottom, |l| (l.y + l.height).max(span_bottom));
            self.capture_block_delete(first, last, first, top, bottom, cx)
        });
        let prev_version = self.version;
        self.edit_block(cx, |text, spans| {
            block_edit::delete_block(text, spans, index)
        });
        if self.version != prev_version {
            self.install_block_delete(pending_delete);
        }
    }

    fn capture_block_delete(
        &self,
        first: usize,
        last: usize,
        after_line: usize,
        span_top: Pixels,
        span_bottom: Pixels,
        cx: &App,
    ) -> Option<block_anim::BlockDelete> {
        if !self.live {
            return None;
        }
        let layout = self.layout.as_ref()?.clone();
        let style = cx
            .try_global::<block_anim::BlockAnim>()
            .map(|b| b.0)
            .unwrap_or_default();
        block_anim::BlockDelete::new(
            layout,
            first,
            last,
            after_line,
            span_top,
            span_bottom,
            style,
        )
    }

    pub(super) fn capture_block_delete_range(
        &self,
        start_byte: usize,
        end_byte: usize,
        keep_empty_line: bool,
        cx: &App,
    ) -> Option<block_anim::BlockDelete> {
        let layout = self.layout.as_ref()?;
        let first = layout.line_for_index(start_byte)?;
        let last_probe = end_byte.saturating_sub(1).max(start_byte);
        let last = layout
            .line_for_index(last_probe)
            .unwrap_or(first)
            .max(first);
        let top = layout.lines.get(first)?.y;
        let last_line = layout.lines.get(last)?;
        let bottom = last_line.y + last_line.height;
        let after_line = if keep_empty_line { first + 1 } else { first };
        self.capture_block_delete(first, last, after_line, top, bottom, cx)
    }

    pub(super) fn install_block_delete(&self, delete: Option<block_anim::BlockDelete>) {
        if let Some(delete) = delete {
            let mut anim = self.anim.borrow_mut();
            anim.block_spawn = None;
            anim.callout_fold = None;
            anim.block_delete = Some(delete);
        }
    }

    /// If a block menu is open (`highlighted_block.is_some()`), hands `key` to the workspace
    /// instead of moving the editor caret or editing text.
    pub(super) fn block_menu_key(&mut self, key: BlockMenuKey, cx: &mut Context<Self>) -> bool {
        if self.highlighted_block.is_none() {
            return false;
        }
        cx.emit(EditorEvent::BlockMenuKey(key));
        true
    }

    /// Selects the top-level block containing the caret (opening its block menu and lift
    /// highlight), or closes it if a block is already selected.
    pub(super) fn select_current_block(&mut self, cx: &mut Context<Self>) {
        if self.highlighted_block.is_some() {
            self.block_menu_at = None;
            cx.emit(EditorEvent::BlockMenu);
            return;
        }
        if !self.handles_visible() || self.marked_range.is_some() {
            return;
        }
        let (Some(bounds), Some(layout)) = (self.last_bounds, self.layout.as_ref()) else {
            return;
        };
        let Some(line) = layout.line_for_index(self.doc.selection().head) else {
            return;
        };
        let Some(block) = layout
            .block_boxes
            .iter()
            .find(|b| b.first <= line && line <= b.last)
        else {
            return;
        };
        if self
            .blocks()
            .and_then(|blocks| blocks.get(block.index).map(|b| b.kind))
            == Some(BlockKind::FrontMatter)
        {
            return;
        }
        let (h_top, h_bottom) = layout.handle_band(block);
        let position = point(
            bounds.origin.x - px(BlockMetrics::HANDLE_WIDTH * 0.5 + 3.0),
            bounds.origin.y + (h_top + h_bottom) * 0.5,
        );
        self.block_menu_at = Some((block.index, position));
        cx.emit(EditorEvent::BlockMenu);
    }

    pub(super) fn move_block_by(&mut self, delta: isize, cx: &mut Context<Self>) {
        let caret = self.doc.selection().head;
        let operation = if delta < 0 {
            block_edit::move_block_up
        } else {
            block_edit::move_block_down
        };
        self.edit_block(cx, |text, spans| operation(text, spans, caret));
    }

    fn edit_block(
        &mut self,
        cx: &mut Context<Self>,
        operation: impl FnOnce(&str, &[Span]) -> Option<diana_core::FormatEdit>,
    ) {
        if self.marked_range.is_none()
            && let Some(spans) = self.spans()
            && let Some(edit) = operation(self.doc.text(), &spans)
        {
            self.edit(cx, |d, now| d.apply_edit(edit, now));
        }
    }

    /// A point (window coordinates) inside the first cell of the first table body row, for
    /// tests of whoever hosts the editor.
    #[cfg(test)]
    pub(crate) fn table_cell_position_for_test(&self) -> Option<Point<Pixels>> {
        let layout = self.layout.as_ref()?;
        let origin = self.last_bounds?.origin;
        layout.lines.iter().find_map(|line| {
            let table = line.table.as_ref()?;
            (!line.cells.is_empty() && !table.header).then(|| {
                origin + point(table.columns[0] + px(1.0), line.y + line.pad_top + px(1.0))
            })
        })
    }

    /// Cancels a handle gesture when its editor loses focus or its document changes.
    pub fn cancel_block_drag(&mut self, cx: &mut Context<Self>) -> bool {
        self.block_drag_focus = None;
        let drag = self.block_drag.take();
        *self.drag_card.borrow_mut() = None;
        Rc::make_mut(&mut self.drag_motion).clear();
        if let Some(drag) = drag {
            let mut anim = self.anim.borrow_mut();
            anim.callout_drag_expand = None;
            if drag.active
                && let Handle::Block(from) = drag.source
                && let Some(layout) = self.layout.as_ref()
                && let Some(block) = layout.block_boxes.get(from)
            {
                let release_origin = element::block_drag_card_origin(self.last_mouse, drag.grab);
                let start_byte = layout.lines[block.first].start;
                anim.block_drop = Some(block_anim::BlockDropAnim::new(
                    release_origin,
                    start_byte,
                    Vec::new(),
                    false,
                ));
            }
            drop(anim);
            cx.notify();
            true
        } else {
            false
        }
    }

    pub(super) fn finish_block_drag(&mut self, position: Point<Pixels>, cx: &mut Context<Self>) {
        self.update_block_slot(position, cx);
        Rc::make_mut(&mut self.drag_motion).clear();
        let Some(drag) = self.block_drag.take() else {
            return;
        };
        *self.drag_card.borrow_mut() = None;
        self.block_drag_focus = None;
        self.anim.borrow_mut().callout_drag_expand = None;
        if drag.active {
            if self
                .scroll
                .as_ref()
                .is_none_or(|scroll| scroll.bounds().contains(&position))
            {
                match drag.source {
                    Handle::Block(from) => {
                        if let Some(target) = drag.target {
                            let release_origin =
                                element::block_drag_card_origin(position, drag.grab);
                            let old_neighbors = self.capture_drop_neighbors(from);
                            let prev_version = self.version;
                            self.move_block_to(from, target, cx);
                            if self.version != prev_version {
                                let moved_start = self.doc.selection().head;
                                let mut anim = self.anim.borrow_mut();
                                anim.block_spawn = None;
                                anim.block_delete = None;
                                anim.block_drop = Some(block_anim::BlockDropAnim::new(
                                    release_origin,
                                    moved_start,
                                    old_neighbors,
                                    true,
                                ));
                            } else if let Some(layout) = self.layout.as_ref()
                                && let Some(block) = layout.block_boxes.get(from)
                            {
                                // No-op drop: spring the card smoothly back home.
                                let start_byte = layout.lines[block.first].start;
                                self.anim.borrow_mut().block_drop =
                                    Some(block_anim::BlockDropAnim::new(
                                        release_origin,
                                        start_byte,
                                        Vec::new(),
                                        false,
                                    ));
                            }
                        }
                    }
                    Handle::Table(start, handle) => {
                        let op = match handle {
                            TableHandle::Row(from) => TableOp::MoveRow {
                                from,
                                to: drag.slot,
                            },
                            TableHandle::Column(from) => TableOp::MoveColumn {
                                from,
                                to: drag.slot,
                            },
                        };
                        self.edit_block(cx, |text, spans| {
                            table_edit::apply_at(text, spans, start, op)
                        });
                    }
                }
            } else if let Handle::Block(from) = drag.source
                && let Some(layout) = self.layout.as_ref()
                && let Some(block) = layout.block_boxes.get(from)
            {
                let release_origin = element::block_drag_card_origin(position, drag.grab);
                let start_byte = layout.lines[block.first].start;
                self.anim.borrow_mut().block_drop = Some(block_anim::BlockDropAnim::new(
                    release_origin,
                    start_byte,
                    Vec::new(),
                    false,
                ));
            }
        } else if self.handle_under_pointer(position) == Some(drag.source) {
            match drag.source {
                Handle::Block(index) => {
                    self.block_menu_at = Some((index, position));
                    cx.emit(EditorEvent::BlockMenu);
                }
                Handle::Table(start, handle) => {
                    self.table_handle_menu_at = Some((start, handle, position));
                    cx.emit(EditorEvent::TableHandleMenu);
                }
            }
        }
        cx.notify();
    }

    fn capture_drop_neighbors(&self, from: usize) -> Vec<(u64, Pixels)> {
        let Some(layout) = self.layout.as_ref() else {
            return Vec::new();
        };
        let Some((m_first, m_last, _, _)) = layout.block_visual_span(from) else {
            return Vec::new();
        };
        let text = self.doc.text();
        layout
            .block_boxes
            .iter()
            .filter(|b| !(b.first >= m_first && b.last <= m_last))
            .map(|b| {
                let start = layout.lines[b.first].start;
                let last = &layout.lines[b.last];
                let end = (last.start + last.len).min(text.len());
                (block_anim::block_text_hash(&text[start..end]), b.top)
            })
            .collect()
    }

    pub(super) fn update_block_slot(&mut self, position: Point<Pixels>, cx: &mut Context<Self>) {
        let (Some(mut drag), Some(layout), Some(bounds)) =
            (self.block_drag, self.layout.as_ref(), self.last_bounds)
        else {
            return;
        };
        let movement = position - drag.start;
        drag.active |= movement.x.abs().max(movement.y.abs()) > px(4.0);
        if drag.active {
            let scroll_delta = self
                .scroll
                .as_ref()
                .map_or(Pixels::ZERO, |s| s.offset().y - self.last_scroll_y);
            let local = position - bounds.origin - point(Pixels::ZERO, scroll_delta);
            match drag.source {
                Handle::Block(from) => {
                    let protect_front = self.blocks().is_some_and(|blocks| {
                        blocks
                            .first()
                            .is_some_and(|block| block.kind == BlockKind::FrontMatter)
                    });
                    drag.target = layout.hit_drop_target_at(local, from, protect_front);
                }
                Handle::Table(start, handle) => {
                    let Some(table) = layout.table_starting_at(start) else {
                        self.cancel_block_drag(cx);
                        return;
                    };
                    drag.slot = table.drop_slot(handle, local);
                    if let Some(geometry) = layout.drag_geometry(drag.source, bounds.size.width) {
                        Rc::make_mut(&mut self.drag_motion).retarget(
                            geometry.count,
                            geometry.from,
                            geometry.group_len,
                            drag.slot,
                            geometry.extent,
                            Instant::now(),
                        );
                    }
                }
            }
        }
        self.block_drag = Some(drag);
    }

    fn block_scroll_target(&self) -> Option<Point<Pixels>> {
        let scroll = self.scroll.as_ref()?;
        self.block_drag.filter(|drag| {
            drag.active && !matches!(drag.source, Handle::Table(_, TableHandle::Column(_)))
        })?;
        let view = scroll.bounds();
        let y = self.last_mouse.y;
        let edge = px(24.0);
        let speed = if y < view.top() + edge {
            (view.top() + edge - y).min(edge) * 0.5
        } else if y > view.bottom() - edge {
            -(y - view.bottom() + edge).min(edge) * 0.5
        } else {
            return None;
        };
        let mut offset = scroll.offset();
        offset.y = (offset.y + speed)
            .min(Pixels::ZERO)
            .max(-scroll.max_offset().y);
        (offset != scroll.offset()).then_some(offset)
    }

    pub(super) fn animate_block_drag(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.block_drag_frame_pending
            || (!self.drag_motion.moving(Instant::now()) && self.block_scroll_target().is_none())
        {
            return;
        }
        self.block_drag_frame_pending = true;
        let editor = cx.weak_entity();
        window.on_next_frame(move |window, cx| {
            editor
                .update(cx, |this, cx| {
                    this.block_drag_frame_pending = false;
                    if this.block_drag.is_none() {
                        return;
                    }
                    if !this.focus.is_focused(window) || !window.is_window_active() {
                        this.cancel_block_drag(cx);
                        return;
                    }
                    if let (Some(scroll), Some(offset)) = (&this.scroll, this.block_scroll_target())
                    {
                        scroll.set_offset(offset);
                    }
                    this.update_block_slot(this.last_mouse, cx);
                    cx.notify();
                    this.animate_block_drag(window, cx);
                })
                .ok();
        });
    }

    pub(super) fn release_block_control(
        &mut self,
        event: &MouseUpEvent,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(action) = self.pressed_control.take() else {
            return false;
        };
        cx.notify();
        if BlockButton::hit(&self.block_controls, event.position) != Some(action) {
            return true;
        }
        match action {
            BlockAction::Copy(_) => {
                if let Some(bounds) = self.last_bounds {
                    self.copy_code_at(event.position - bounds.origin, bounds.size.width, cx);
                }
            }
            BlockAction::Diagram(start, mode) => self.set_diagram_view(start, mode, cx),
            BlockAction::CalloutIcon(start) => {
                self.callout_icon_at = Some(start);
                cx.emit(EditorEvent::CalloutIcon);
            }
            BlockAction::CalloutFold(start) => self.toggle_callout_fold(start, cx),
            BlockAction::Card(start, card_action) => match card_action {
                CardAction::Edit => self.edit_card_source(start, cx),
                CardAction::Refresh => self.refresh_card(start, cx),
                CardAction::Copy => self.copy_card_url(start, cx),
            },
            BlockAction::EditDrawing(line_idx) => {
                if let Some(path) = self
                    .layout
                    .as_ref()
                    .and_then(|layout| layout.lines.get(line_idx))
                    .and_then(|line| self.editable_canvas_path_for_line(line))
                {
                    self.request_edit_drawing(path, cx);
                }
            }
        }
        true
    }
}
