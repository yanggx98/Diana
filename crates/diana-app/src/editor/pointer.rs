use super::*;
use gpui::{MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent};

/// What a mouse press did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Press {
    /// The selection was placed (a drag may follow).
    Placed,
    /// A task checkbox was toggled.
    Toggled,
    /// A web link was clicked with Ctrl/Cmd: the caller opens this address.
    Link(String),
    /// A link to a local file (a note) was clicked with Ctrl/Cmd; this is its address as
    /// written in the note.
    NoteLink(String),
    /// A `#tag` was clicked with Ctrl/Cmd; this is its name without the `#`.
    Tag(String),
}

/// The task checkbox or link at source offset `index` (a checkbox includes its far edge, a
/// link does not), preferring the smaller one when they nest.
pub(crate) fn hit_span(spans: &[Span], index: usize) -> Option<&Span> {
    spans
        .iter()
        .filter(|s| match s.kind {
            markdown::SpanKind::Task { .. } => s.range.start <= index && index <= s.range.end,
            markdown::SpanKind::Link | markdown::SpanKind::Tag => {
                s.range.start <= index && index < s.range.end
            }
            _ => false,
        })
        .min_by_key(|s| s.range.len())
}

/// The address a link points to, for inline links and autolinks; `None` for reference links.
pub(crate) fn link_destination(text: &str, link: &Span) -> Option<String> {
    let src = text.get(link.range.clone())?;
    if src.starts_with('<') && src.ends_with('>') {
        return Some(src[1..src.len() - 1].to_owned());
    }
    let at = src.rfind("](")?;
    let rest = src[at + 2..].strip_suffix(')')?.trim();
    let url = if let Some(inner) = rest.strip_prefix('<') {
        inner.split('>').next()?
    } else {
        rest.split_whitespace().next()?
    };
    Some(url.to_owned())
}

impl Editor {
    pub(super) fn index_for_mouse(&self, position: Point<Pixels>) -> usize {
        let (Some(bounds), Some(layout)) = (self.last_bounds.as_ref(), self.layout.as_ref()) else {
            return 0;
        };
        let raw = layout.index_for_position(position - bounds.origin);
        self.doc.text().floor_char_boundary(raw)
    }

    /// A right click in a table cell opens the table menu; on a callout header opens the callout
    /// style menu; elsewhere in Live mode opens the slash command menu at the pointer.
    pub(crate) fn on_right_mouse_down(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let (Some(bounds), Some(layout)) = (self.last_bounds, self.layout.as_ref()) {
            let local = event.position - bounds.origin;
            if let Some(cbox) = layout.card_box_at(local) {
                let start = cbox.start;
                if let Some(index) = self
                    .blocks()
                    .and_then(|blocks| blocks.iter().position(|block| block.range.start == start))
                {
                    window.focus(&self.focus, cx);
                    self.unmark();
                    self.doc.set_selection(Selection::caret(start));
                    self.moved(cx);
                    self.block_menu_at = Some((index, event.position));
                    cx.emit(EditorEvent::BlockMenu);
                    return;
                }
            }
            if let Some(line_idx) = layout.image_at(local)
                && self
                    .editable_canvas_path_for_line(&layout.lines[line_idx])
                    .is_some()
            {
                let start = layout.lines[line_idx].start;
                if let Some(index) = self
                    .blocks()
                    .and_then(|blocks| blocks.iter().position(|block| block.range.start == start))
                {
                    window.focus(&self.focus, cx);
                    self.unmark();
                    self.doc.set_selection(Selection::caret(start));
                    self.moved(cx);
                    self.block_menu_at = Some((index, event.position));
                    cx.emit(EditorEvent::BlockMenu);
                    return;
                }
            }
            if let Some(callout) = layout
                .callout_box_at(local, bounds.size.width)
                .filter(|b| local.y >= b.top && local.y <= b.header_bottom)
                && let Some(index) = self.blocks().and_then(|blocks| {
                    blocks
                        .iter()
                        .position(|block| block.range.start == callout.start)
                })
            {
                self.block_menu_at = Some((index, event.position));
                cx.emit(EditorEvent::BlockMenu);
                return;
            }
        }
        let index = self.index_for_mouse(event.position);
        if self.layout.as_ref().is_some_and(|l| l.on_table_cell(index)) {
            window.focus(&self.focus, cx);
            self.unmark();
            // a selection that holds the click stays, as in any menu
            if !self.doc.selection().range().contains(&index) || self.doc.selection().is_empty() {
                self.doc.set_selection(Selection::caret(index));
            }
            self.moved(cx);
            self.table_menu_at = Some(event.position);
            cx.emit(EditorEvent::TableMenu);
            return;
        }
        if !self.live {
            return;
        }
        window.focus(&self.focus, cx);
        self.unmark();
        if self.doc.selection().is_empty() || !self.doc.selection().range().contains(&index) {
            self.doc.set_selection(Selection::caret(index));
        }
        self.moved(cx);
        if let Some(trigger) = self
            .spans()
            .and_then(|spans| slash::trigger_at(self.doc.text(), index, &spans))
            .filter(self.slash_has_matches)
        {
            self.slash_dismissed = None;
            self.slash = Some(trigger);
            self.slash_at_mouse = Some(event.position);
            cx.emit(EditorEvent::Slash);
            self.sync_selection_menu(cx);
            cx.notify();
        }
    }

    /// Where the table menu was asked for (see [`EditorEvent::TableMenu`]).
    pub fn take_table_menu(&mut self) -> Option<Point<Pixels>> {
        self.table_menu_at.take()
    }

    /// The callout header offset whose icon was clicked (see [`EditorEvent::CalloutIcon`]).
    pub fn take_callout_icon(&mut self) -> Option<usize> {
        self.callout_icon_at.take()
    }

    pub(super) fn on_mouse_down(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.ctrl_tap.cancel(event.modifiers.control);
        if let Some(action) = BlockButton::hit(&self.block_controls, event.position) {
            self.pressed_control = Some(action);
            self.last_diagram_click = None;
            cx.notify();
            return;
        }
        window.focus(&self.focus, cx);
        if let Some(source) = self.handle_under_pointer(event.position)
            && let Some(bounds) = self.last_bounds
            && let Some(geometry) = self
                .layout
                .as_ref()
                .and_then(|layout| layout.drag_geometry(source, bounds.size.width))
        {
            let grab = event.position - bounds.origin - geometry.bounds.origin;
            self.block_drag = Some(BlockDrag {
                source,
                slot: 0,
                target: None,
                start: event.position,
                grab,
                active: false,
            });
            let focus = self.focus.clone();
            self.block_drag_focus = Some(cx.on_focus_out(&focus, window, |this, _, _, cx| {
                this.cancel_block_drag(cx);
            }));
            return;
        }
        self.unmark();
        if self.press_card(event.position, event.modifiers.secondary(cx), cx) {
            return;
        }
        // a double click on a picture or diagram shows it larger
        if event.click_count == 2 && !event.modifiers.shift {
            if self.enlarge_picture_at(event.position, cx) {
                self.last_diagram_click = None;
                return;
            }
            if let Some((at_time, enlarged, prev_selection)) = self.last_diagram_click.take()
                && at_time.elapsed() <= Duration::from_millis(500)
            {
                self.doc.set_selection(prev_selection);
                self.enlarged = Some(enlarged);
                self.moved(cx);
                cx.emit(EditorEvent::ImageClick);
                return;
            }
        }
        self.last_diagram_click = if event.click_count == 1 && !event.modifiers.shift {
            self.last_bounds.and_then(|bounds| {
                let local = event.position - bounds.origin;
                let enlarged = self.picture_at_local(local).filter(|e| e.surface)?;
                Some((Instant::now(), enlarged, self.doc.selection()))
            })
        } else {
            None
        };
        let index = self.index_for_mouse(event.position);
        let press = self.press(
            index,
            event.click_count,
            event.modifiers.shift,
            event.modifiers.secondary(cx),
            cx,
        );
        match press {
            Press::Placed => {
                // a click on a picture selects it: the caret stands at its line's start
                self.snap_to_picture();
                self.drag = Some(Drag {
                    origin: self.doc.selection(),
                    click_count: event.click_count,
                });
                self.last_mouse = event.position;
                self.start_autoscroll(cx);
            }
            Press::Toggled => {}
            Press::Link(url) => cx.open_url(&url),
            Press::NoteLink(address) => self.request_note_link(address, cx),
            Press::Tag(name) => self.request_tag(name, cx),
        }
    }

    /// Tells the owner that the note link `address` was clicked (see [`EditorEvent::NoteLink`]).
    pub(crate) fn request_note_link(&mut self, address: String, cx: &mut Context<Self>) {
        self.note_link = Some(address);
        cx.emit(EditorEvent::NoteLink);
    }

    /// The address of the note link that was just clicked (see [`EditorEvent::NoteLink`]).
    pub fn take_note_link(&mut self) -> Option<String> {
        self.note_link.take()
    }

    /// Tells the owner that the tag `name` (no `#`) was clicked (see [`EditorEvent::TagClick`]).
    pub(crate) fn request_tag(&mut self, name: String, cx: &mut Context<Self>) {
        self.tag_click = Some(name);
        cx.emit(EditorEvent::TagClick);
    }

    /// The name of the tag that was just clicked (see [`EditorEvent::TagClick`]).
    pub fn take_tag(&mut self) -> Option<String> {
        self.tag_click.take()
    }

    /// A mouse press at source offset `index`. In Live mode a plain click on a task checkbox
    /// toggles it (the selection stays where it was) and a Ctrl/Cmd click on a web link asks
    /// the caller to open it; anything else places the selection.
    pub(crate) fn press(
        &mut self,
        index: usize,
        click_count: usize,
        shift: bool,
        link_click: bool,
        cx: &mut Context<Self>,
    ) -> Press {
        if self.live
            && click_count <= 1
            && !shift
            && let Some(spans) = self.spans()
            && let Some(span) = hit_span(&spans, index)
        {
            match span.kind {
                markdown::SpanKind::Task { checked } => {
                    let line = self.doc.text()[..span.range.start]
                        .bytes()
                        .filter(|&b| b == b'\n')
                        .count();
                    let (range, replacement) =
                        diana_core::toggle_task(self.doc.text(), span.range.clone());
                    let before = self.doc.selection();
                    self.edit(cx, |d, now| {
                        d.replace(range, replacement, diana_core::EditKind::Other, now)
                    });
                    self.doc.set_selection(before);
                    // the caret did not move: do not scroll back to it
                    self.reveal_caret = false;
                    self.anim.borrow_mut().trigger_checkbox(line, !checked);
                    return Press::Toggled;
                }
                markdown::SpanKind::Tag if link_click => {
                    let name = self.doc.text()[span.range.start + 1..span.range.end].to_owned();
                    return Press::Tag(name);
                }
                markdown::SpanKind::Link if link_click => {
                    if let Some(url) = link_destination(self.doc.text(), span) {
                        if url.starts_with("http://") || url.starts_with("https://") {
                            return Press::Link(url);
                        }
                        // other schemes (mailto:, ...) are not opened; the rest is a file
                        if !diana_core::link::has_scheme(&url) && !url.trim().is_empty() {
                            return Press::NoteLink(url);
                        }
                    }
                }
                _ => {}
            }
        }
        let extend = shift.then_some(self.doc.selection());
        let selection = click_selection(self.doc.text(), index, click_count, extend);
        self.doc.set_selection(selection);
        self.moved(cx);
        Press::Placed
    }

    pub(super) fn on_mouse_up(
        &mut self,
        event: &MouseUpEvent,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.release_block_control(event, cx) {
            return;
        }
        self.finish_block_drag(event.position, cx);
        self.drag = None;
        self.sync_selection_menu(cx);
        cx.notify();
    }

    fn update_hover(&mut self, position: Point<Pixels>, cx: &mut Context<Self>) {
        let hovered_control = BlockButton::hit(&self.block_controls, position);
        let hovered_control_blocks = match (self.last_bounds, self.layout.as_ref()) {
            (Some(bounds), Some(layout))
                if self
                    .block_control_clip
                    .is_some_and(|clip| clip.contains(&position)) =>
            {
                HoveredBlocks::at(layout, bounds, position)
            }
            _ => HoveredBlocks::default(),
        };
        let table = self.table_under_pointer(position);
        let block = self.block_under_pointer(position);
        if hovered_control != self.hovered_control
            || hovered_control_blocks != self.hovered_control_blocks
            || table != self.hovered_table
            || block != self.hovered_block
        {
            self.hovered_control = hovered_control;
            self.hovered_control_blocks = hovered_control_blocks;
            self.hovered_table = table;
            self.hovered_block = block;
            cx.notify();
        }
        let hovered_card = match (self.last_bounds, self.layout.as_ref()) {
            (Some(bounds), Some(layout)) => layout
                .card_box_at(position - bounds.origin)
                .map(|b| b.start),
            _ => None,
        };
        if hovered_card != self.hovered_card {
            self.hovered_card = hovered_card;
            cx.notify();
        }
    }

    pub(crate) fn on_mouse_move(
        &mut self,
        event: &MouseMoveEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.block_drag.is_some() {
            if event.pressed_button != Some(MouseButton::Left) {
                self.cancel_block_drag(cx);
            } else {
                self.last_mouse = event.position;
                self.update_block_slot(event.position, cx);
                self.animate_block_drag(window, cx);
                cx.notify();
            }
            return;
        }
        if self.pressed_control.is_some() && event.pressed_button != Some(MouseButton::Left) {
            self.pressed_control = None;
            cx.notify();
        }
        let Some(drag) = self.drag else {
            self.update_hover(event.position, cx);
            return;
        };
        if event.pressed_button != Some(MouseButton::Left) {
            self.drag = None;
            self.sync_selection_menu(cx);
            return;
        }
        self.last_mouse = event.position;
        self.extend_drag(drag, cx);
    }

    pub(super) fn extend_drag(&mut self, drag: Drag, cx: &mut Context<Self>) {
        if self.layout_version != self.version {
            return;
        }
        let index = self.index_for_mouse(self.last_mouse);
        let selection = drag_selection(self.doc.text(), drag.origin, drag.click_count, index);
        if selection != self.doc.selection() {
            self.doc.set_selection(selection);
            self.moved(cx);
            self.reveal_caret = false;
        }
    }

    /// While a drag is held past the top or bottom of the visible area, keep scrolling (the
    /// mouse stops sending events when it rests, so a timer drives it).
    fn start_autoscroll(&mut self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(16))
                    .await;
                let keep_going = this
                    .update(cx, |editor, cx| {
                        let Some(drag) = editor.drag else {
                            return false;
                        };
                        if let Some(scroll) = &editor.scroll {
                            let view = scroll.bounds();
                            let y = editor.last_mouse.y;
                            let beyond = if y < view.top() {
                                y - view.top()
                            } else if y > view.bottom() {
                                y - view.bottom()
                            } else {
                                Pixels::ZERO
                            };
                            if beyond != Pixels::ZERO {
                                let mut offset = scroll.offset();
                                let max = scroll.max_offset().y;
                                offset.y = (offset.y - beyond * 0.25).min(Pixels::ZERO).max(-max);
                                scroll.set_offset(offset);
                                editor.extend_drag(drag, cx);
                                cx.notify();
                            }
                        }
                        true
                    })
                    .unwrap_or(false);
                if !keep_going {
                    break;
                }
            }
        })
        .detach();
    }
}
