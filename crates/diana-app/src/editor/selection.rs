use super::*;

/// The selection a click makes. `extend_from` is the old selection for a shift-click.
pub(crate) fn click_selection(
    text: &str,
    index: usize,
    click_count: usize,
    extend_from: Option<Selection>,
) -> Selection {
    match click_count {
        0 | 1 => match extend_from {
            Some(old) => Selection {
                anchor: old.anchor,
                head: index,
            },
            None => Selection::caret(index),
        },
        2 => {
            let r = motion::word_range_at(text, index);
            Selection {
                anchor: r.start,
                head: r.end,
            }
        }
        _ => {
            let r = line_with_newline(text, index);
            Selection {
                anchor: r.start,
                head: r.end,
            }
        }
    }
}

fn line_with_newline(text: &str, index: usize) -> Range<usize> {
    let r = motion::line_range(text, index);
    r.start..(r.end + 1).min(text.len())
}

/// The selection while dragging from `origin` to `index`: character-wise after a single click,
/// word-wise after a double click, line-wise after a triple click.
pub(crate) fn drag_selection(
    text: &str,
    origin: Selection,
    click_count: usize,
    index: usize,
) -> Selection {
    if click_count <= 1 {
        return Selection {
            anchor: origin.anchor,
            head: index,
        };
    }
    let from = origin.range();
    let to = if click_count == 2 {
        motion::word_range_at(text, index)
    } else {
        line_with_newline(text, index)
    };
    if to.start < from.start {
        Selection {
            anchor: from.end,
            head: to.start,
        }
    } else {
        Selection {
            anchor: from.start,
            head: to.end,
        }
    }
}

impl Editor {
    /// Window coordinates of the current non-empty selection's first line in Live mode, for
    /// anchoring the Notion-style selection formatting menu. Returns `None` while dragging,
    /// composing with an IME, showing the slash menu, or when scrolled out of view.
    pub fn selection_anchor(&self) -> Option<gpui::Bounds<Pixels>> {
        if !self.live
            || self.marked_range.is_some()
            || self.slash.is_some()
            || self.drag.is_some()
            || self.block_drag.is_some()
        {
            return None;
        }
        let sel = self.doc.selection();
        if sel.is_empty() {
            return None;
        }
        let layout = self.layout.as_ref()?;
        let bounds = self.last_bounds?;
        let moved = self
            .scroll
            .as_ref()
            .map_or(Pixels::ZERO, |s| s.offset().y - self.last_scroll_y);
        let range = sel.range();
        let p_start = layout.position_for_index(range.start);
        let p_end = layout.position_for_index(range.end);
        let line_h = layout.line_height_at(range.start);
        let (left, width) = if (p_start.y - p_end.y).abs() < px(1.0) {
            (
                p_start.x.min(p_end.x),
                (p_end.x - p_start.x).abs().max(px(1.0)),
            )
        } else {
            let right = bounds.size.width.max(p_start.x + px(1.0));
            (p_start.x, (right - p_start.x).max(px(1.0)))
        };
        let top = bounds.origin.y + moved + p_start.y;
        if let Some(scroll) = &self.scroll {
            let view = scroll.bounds();
            if view.size.height > Pixels::ZERO && (top + line_h < view.top() || top > view.bottom())
            {
                return None;
            }
        }
        Some(gpui::Bounds::new(
            point(bounds.origin.x + left, top),
            gpui::size(width, line_h),
        ))
    }

    /// Emits [`EditorEvent::SelectionChanged`] whenever the selection menu should appear, move,
    /// or disappear, without notifying on ordinary caret blinks.
    pub(super) fn sync_selection_menu(&mut self, cx: &mut Context<Self>) {
        let sel = self.doc.selection();
        let next = if self.live
            && !sel.is_empty()
            && self.marked_range.is_none()
            && self.slash.is_none()
            && self.drag.is_none()
            && self.block_drag.is_none()
        {
            Some(sel.range())
        } else {
            None
        };
        if next != self.selection_menu_sig {
            self.selection_menu_sig = next;
            cx.emit(EditorEvent::SelectionChanged);
        }
    }

    /// Byte offset where the visible body starts in Live mode (past hidden front matter).
    pub(super) fn visible_start(&self) -> usize {
        if !self.live {
            return 0;
        }
        layout::hidden_front_matter_len(self.doc.text())
    }

    /// Keeps the caret and selection out of front matter hidden in Live mode.
    pub(super) fn clamp_selection_to_visible(&mut self) {
        let min = self.visible_start();
        if min == 0 {
            return;
        }
        let sel = self.doc.selection();
        if sel.anchor < min || sel.head < min {
            self.doc.set_selection(Selection {
                anchor: sel.anchor.max(min),
                head: sel.head.max(min),
            });
        }
    }

    /// Jumps to `line` (zero-based; past the end means the last line): the caret goes to its start
    /// and the next few frames keep that line at the top of the view. The position is worked out
    /// from the layout of each frame, so it is right even where line heights were only guessed.
    pub fn go_to_line(&mut self, line: usize, cx: &mut Context<Self>) {
        let (offset, _) = self.line_start_offset(line);
        self.doc.set_selection(Selection::caret(offset));
        self.align_top.set(ALIGN_FRAMES);
        {
            let mut anim = self.anim.borrow_mut();
            anim.caret_visual = None;
            anim.caret_scroll.cancel();
            anim.jump_flash = None;
        }
        self.moved(cx);
    }

    /// Navigates to `line` inside the current note (e.g. clicking an outline heading), honoring
    /// [`OutlineScroll`] and [`TypewriterMode`] and flashing a subtle highlight on the destination
    /// line.
    pub fn go_to_line_smooth(&mut self, line: usize, cx: &mut Context<Self>) {
        let (offset, target_line) = self.line_start_offset(line);
        self.doc.set_selection(Selection::caret(offset));
        let style = cx
            .try_global::<OutlineScroll>()
            .map_or_else(OutlineScrollStyle::default, |s| s.0);
        let typewriter = cx.try_global::<TypewriterMode>().is_some_and(|t| t.0);
        {
            let mut anim = self.anim.borrow_mut();
            anim.caret_visual = None;
            anim.jump_flash = Some(scroll::JumpFlash::new(target_line, Instant::now()));
            if style == OutlineScrollStyle::Instant && !typewriter {
                anim.caret_scroll.cancel();
                self.align_top.set(ALIGN_FRAMES);
            } else {
                self.align_top.set(0);
                anim.caret_scroll.start_jump(style);
            }
        }
        self.moved(cx);
        if self.align_top.get() == 0 {
            // Let CaretScroll keep its Jump goal rather than reverting to FollowCaret.
            self.reveal_caret = false;
        }
    }

    /// Byte offset of the start of `line` (clamped to `text.len()`) and the resolved line index.
    fn line_start_offset(&self, line: usize) -> (usize, usize) {
        let text = self.doc.text();
        let mut offset = 0;
        let mut last_line = 0;
        for (i, l) in text.split('\n').enumerate() {
            last_line = i;
            if i < line {
                offset += l.len() + 1;
            }
        }
        (offset.min(text.len()), line.min(last_line))
    }

    /// Called when the user scrolls manually (wheel or touchpad): cancels any caret-follow scroll
    /// and gently fades out the typewriter focus veil so the user can browse freely.
    pub fn on_manual_scroll(&self) {
        let mut anim = self.anim.borrow_mut();
        anim.caret_scroll.cancel();
        anim.focus_dim.yield_to_browse();
    }

    /// Whether the editor is currently scrolling to keep the caret in view.
    pub fn is_caret_scrolling(&self) -> bool {
        self.reveal_caret || self.anim.borrow().caret_scroll.is_active()
    }

    /// The line (zero-based) at the top of the visible part of the note, from the last paint.
    /// `None` before the first paint or without a scroll container.
    #[cfg(test)]
    pub fn top_line(&self) -> Option<usize> {
        let layout = self.layout.as_ref()?;
        let bounds = self.last_bounds?;
        let scroll = self.scroll.as_ref()?;
        // where the editor's top is now: it moves with the scroll offset since the last paint
        let top = bounds.origin.y + (scroll.offset().y - self.last_scroll_y);
        let probe = (scroll.bounds().top() + px(24.0) - top).max(Pixels::ZERO);
        let index = layout.lines.partition_point(|l| l.y + l.height <= probe);
        Some(index.min(layout.lines.len().saturating_sub(1)))
    }

    /// Scroll-spy state for `heading_lines` (zero-based source lines) against the current
    /// viewport in content coordinates.
    pub fn outline_scroll_state(&self, heading_lines: &[usize]) -> OutlineScrollState {
        if heading_lines.is_empty() {
            return OutlineScrollState::default();
        }
        let (Some(layout), Some(bounds), Some(scroll)) =
            (self.layout.as_ref(), self.last_bounds, self.scroll.as_ref())
        else {
            return OutlineScrollState::default();
        };
        let view = scroll.bounds();
        if view.size.height <= Pixels::ZERO {
            return OutlineScrollState::default();
        }
        let editor_top = bounds.origin.y + (scroll.offset().y - self.last_scroll_y);
        let vis_top = view.top() - editor_top;
        let vis_bottom = view.bottom() - editor_top;
        let max_scroll = scroll.max_offset().y.max(Pixels::ZERO);
        let at_bottom = max_scroll > Pixels::ZERO && (-scroll.offset().y) >= max_scroll - px(4.0);
        let spans: Vec<Option<(Pixels, Pixels)>> = heading_lines
            .iter()
            .map(|&line_idx| {
                let line = layout.lines.get(line_idx)?;
                let top = line.y + line.pad_top;
                let bottom = (line.y + line.height - line.pad_bottom).max(top);
                Some((top, bottom))
            })
            .collect();
        compute_outline_scroll(&spans, vis_top, vis_bottom, at_bottom)
    }

    /// One step left or right. Inside a table the caret jumps over the pipes and spaces
    /// between cells instead of stopping on each of them.
    pub(super) fn step(&mut self, right: bool, extend: bool, cx: &mut Context<Self>) {
        // from a picture the caret goes to the neighbouring line, not through its hidden Markdown
        if !extend && let Some(line) = self.picture_line() {
            let to = if right {
                (line.end + 1).min(self.doc.text().len())
            } else {
                line.start.saturating_sub(1)
            };
            self.doc.set_selection(Selection::caret(to));
            self.moved(cx);
            return;
        }
        let selection = self.doc.selection();
        if !right
            && (extend || selection.is_empty())
            && let Some((line, content)) = self
                .callout_title_at(selection.head)
                .or_else(|| self.quote_content_at(selection.head))
            && selection.head == content.start
        {
            let to = if line > 0 { line - 1 } else { content.start };
            self.doc.set_selection(Selection {
                anchor: if extend { selection.anchor } else { to },
                head: to,
            });
            self.moved(cx);
            return;
        }
        if right {
            self.doc.move_right(extend);
        } else {
            self.doc.move_left(extend);
        }
        let sel = self.doc.selection();
        if let Some(to) = self
            .layout
            .as_ref()
            .and_then(|l| l.table_snap(sel.head, right))
        {
            self.doc.set_selection(Selection {
                anchor: if extend { sel.anchor } else { to },
                head: to,
            });
        }
        self.clamp_selection_to_visible();
        self.moved(cx);
    }

    /// Runs a caret movement on the document.
    pub(super) fn motion(&mut self, cx: &mut Context<Self>, f: impl FnOnce(&mut Document)) {
        f(&mut self.doc);
        self.clamp_selection_to_visible();
        self.moved(cx);
    }

    // ---- vertical movement (needs the layout) ------------------------------------------

    pub(super) fn vertical(
        &mut self,
        down: bool,
        extend: bool,
        pages: bool,
        cx: &mut Context<Self>,
    ) {
        let Some(layout) = &self.layout else {
            return;
        };
        let sel = self.doc.selection();
        let at = layout.position_for_index(sel.head);
        let x = self.goal_x.unwrap_or(at.x);
        let len = self.doc.text().len();
        let target = if pages {
            let page = self
                .scroll
                .as_ref()
                .map_or(px(400.0), |s| s.bounds().size.height);
            let y = if down { at.y + page } else { at.y - page };
            if y < Pixels::ZERO {
                layout.first_visible_offset()
            } else if y >= layout.total_height {
                len
            } else {
                layout.index_for_position(point(x, y))
            }
        } else if down {
            layout.index_below(sel.head, x, len)
        } else {
            layout.index_above(sel.head, x)
        };
        let anchor = if extend { sel.anchor } else { target };
        self.doc.set_selection(Selection {
            anchor,
            head: target,
        });
        self.moved(cx);
        self.goal_x = Some(x);
    }

    pub(super) fn row_edge(&mut self, end: bool, extend: bool, cx: &mut Context<Self>) {
        let Some(layout) = &self.layout else {
            return;
        };
        let sel = self.doc.selection();
        let row = layout.row_range(sel.head);
        let target = if end { row.end } else { row.start };
        let anchor = if extend { sel.anchor } else { target };
        self.doc.set_selection(Selection {
            anchor,
            head: target,
        });
        self.moved(cx);
    }

    // ---- clipboard ---------------------------------------------------------------------

    /// Selects `range` (clamped to the text, moved to character boundaries) and scrolls it into
    /// view; the way to show a search result.
    pub fn select_range(&mut self, range: Range<usize>, cx: &mut Context<Self>) {
        let text = self.doc.text();
        let floor = |mut at: usize| {
            at = at.min(text.len());
            while !text.is_char_boundary(at) {
                at -= 1;
            }
            at
        };
        let (start, end) = (floor(range.start), floor(range.end));
        self.doc.set_selection(Selection {
            anchor: start,
            head: end,
        });
        self.moved(cx);
    }

    /// Sets the in-note search matches to highlight and which one is active.
    pub fn set_search_matches(
        &mut self,
        matches: Vec<Range<usize>>,
        active: Option<usize>,
        cx: &mut Context<Self>,
    ) {
        self.search_matches = matches;
        self.active_match = active;
        cx.notify();
    }

    /// Clears all in-note search match highlights.
    pub fn clear_search_matches(&mut self, cx: &mut Context<Self>) {
        if !self.search_matches.is_empty() || self.active_match.is_some() {
            self.search_matches.clear();
            self.active_match = None;
            cx.notify();
        }
    }

    /// The currently selected text, or `None` when the selection is empty.
    pub fn selected_text(&self) -> Option<&str> {
        let sel = self.doc.selection();
        if sel.is_empty() {
            return None;
        }
        self.doc.text().get(sel.range())
    }

    /// Expands the selection to the next structural Markdown level (word, paired brackets/quotes,
    /// inline element, sentence, line/cell, block, list hierarchy, heading section, document),
    /// recording the previous selection so [`Self::shrink_selection`] can step back cleanly.
    pub fn expand_selection(&mut self, cx: &mut Context<Self>) {
        if self.marked_range.is_some() || self.drag.is_some() || self.block_drag.is_some() {
            return;
        }
        let text = self.doc.text();
        let scope = self.visible_start()..text.len();
        let current = self.doc.selection();
        let next = if let (Some(spans), Some(blocks)) = (self.spans(), self.blocks()) {
            diana_core::smart_select::expand_selection(
                text, &spans, &blocks, current, scope, self.live,
            )
        } else {
            let spans = markdown::parse(text);
            let blocks = block_edit::blocks(text, &spans);
            diana_core::smart_select::expand_selection(
                text, &spans, &blocks, current, scope, self.live,
            )
        };
        let Some(level) = next else {
            return;
        };
        self.expand_stack.push(current);
        self.doc.set_selection(Selection {
            anchor: level.range.start,
            head: level.range.end,
        });
        self.clamp_selection_to_visible();
        self.moved_inner(true, cx);
    }

    /// Restores the previous selection step recorded by [`Self::expand_selection`].
    pub fn shrink_selection(&mut self, cx: &mut Context<Self>) {
        if self.marked_range.is_some() || self.drag.is_some() || self.block_drag.is_some() {
            return;
        }
        let Some(prev) = self.expand_stack.pop() else {
            return;
        };
        let text = self.doc.text();
        let len = text.len();
        let anchor = text.floor_char_boundary(prev.anchor.min(len));
        let head = text.floor_char_boundary(prev.head.min(len));
        self.doc.set_selection(Selection { anchor, head });
        self.clamp_selection_to_visible();
        self.moved_inner(true, cx);
    }
}

/// Result of mapping the open editor's viewport onto a list of heading line indices.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct OutlineScrollState {
    /// Index of the primary active heading (the last heading whose visual top is above the
    /// upper reading line, or the last visible heading when scrolled to the bottom).
    pub active: usize,
    /// Inclusive range `(first, last)` of heading indices currently visible in the viewport.
    pub visible: Option<(usize, usize)>,
}

/// Pure scroll-spy calculation for heading visual spans `(top, bottom)` in content space.
pub(crate) fn compute_outline_scroll(
    spans: &[Option<(Pixels, Pixels)>],
    vis_top: Pixels,
    vis_bottom: Pixels,
    at_bottom: bool,
) -> OutlineScrollState {
    if spans.is_empty() || vis_bottom <= vis_top {
        return OutlineScrollState::default();
    }
    let view_h = vis_bottom - vis_top;
    // Upper-quarter reading line (clamped to 56..=120 px) stays well below JUMP_TOP_MARGIN (24 px)
    // so headings near the top are immediately active and blank lines above never pull focus back.
    let lead = (view_h * 0.25).max(px(56.0)).min(px(120.0));
    let probe = vis_top + lead;

    let mut active = 0usize;
    let mut visible: Option<(usize, usize)> = None;
    let mut last_valid = None;

    for (i, span) in spans.iter().enumerate() {
        let Some((top, bottom)) = *span else {
            continue;
        };
        last_valid = Some(i);
        if top <= probe {
            active = i;
        }
        if bottom >= vis_top && top <= vis_bottom {
            visible = match visible {
                Some((first, _)) => Some((first, i)),
                None => Some((i, i)),
            };
        }
    }

    if at_bottom
        && let (Some(last_idx), Some((_, last_vis))) = (last_valid, visible)
        && last_vis == last_idx
    {
        active = last_idx;
    }

    OutlineScrollState { active, visible }
}
