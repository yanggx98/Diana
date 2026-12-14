use super::*;

impl Editor {
    pub fn callout_for_block(
        &self,
        index: usize,
    ) -> Option<(usize, diana_core::callout::CalloutHeader)> {
        let blocks = self.blocks()?;
        let block = blocks
            .get(index)
            .filter(|block| block.kind == BlockKind::Quote)?;
        let start = block.range.start;
        Some((start, self.callout_header_at(start)?))
    }

    /// Parsed callout header at `line_start`, if that line is a callout header.
    pub fn callout_header_at(
        &self,
        line_start: usize,
    ) -> Option<diana_core::callout::CalloutHeader> {
        let text = self.doc.text();
        if line_start > text.len() || !text.is_char_boundary(line_start) {
            return None;
        }
        let range = motion::line_range(text, line_start);
        diana_core::callout::parse_header_line(&text[range])
    }

    /// Rewrites a callout's header line (`color=`, `icon=`, type, fold) as one undo step.
    pub fn update_callout(
        &mut self,
        line_start: usize,
        update: diana_core::callout::CalloutUpdate,
        cx: &mut Context<Self>,
    ) -> bool {
        let new_fold = update.fold;
        let Some(edit) = diana_core::callout::update_header(self.doc.text(), line_start, update)
        else {
            return false;
        };
        let mut edit = edit;
        let old = &self.doc.text()[edit.range.clone()];
        if old == edit.replacement {
            return false;
        }
        let old_title = diana_core::callout::title_range(old).unwrap_or(0..0);
        let new_title = diana_core::callout::title_range(&edit.replacement).unwrap_or(0..0);
        let map = |at: usize| {
            if at < edit.range.start {
                at
            } else if at > edit.range.end {
                edit.range.start + edit.replacement.len() + (at - edit.range.end)
            } else {
                let old_index = (at - edit.range.start).saturating_sub(old_title.start);
                let new_text = &edit.replacement[new_title.clone()];
                let mut index = old_index.min(new_text.len());
                while !new_text.is_char_boundary(index) {
                    index -= 1;
                }
                edit.range.start + new_title.start + index
            }
        };
        let selection = self.doc.selection();
        edit.selection = Selection {
            anchor: map(selection.anchor),
            head: map(selection.head),
        };
        self.doc.apply_edit(edit, Instant::now());
        self.unmark();
        if new_fold.is_some() && self.callout_folds.remove(&line_start).is_some() {
            self.callout_fold_rev = self.callout_fold_rev.wrapping_add(1);
        }
        self.changed_with(Some(line_start), cx);
        true
    }

    pub(super) fn toggle_callout_fold(&mut self, line_start: usize, cx: &mut Context<Self>) {
        let Some((layout, card)) = self.layout.as_ref().and_then(|layout| {
            layout
                .callout_boxes
                .iter()
                .find(|card| card.start == line_start)
                .map(|card| (layout, card))
        }) else {
            return;
        };
        let folded = !card.folded;
        let header_end = layout.lines[card.first].start + layout.lines[card.first].len;
        let last = &layout.lines[card.last];
        let selection = self.doc.selection().range();
        let selection_inside =
            selection.end > header_end && selection.start <= last.start + last.len;
        self.start_callout_fold_anim(line_start, folded);
        self.callout_folds.insert(line_start, folded);
        self.callout_fold_rev = self.callout_fold_rev.wrapping_add(1);
        if folded && selection_inside {
            self.doc.set_selection(Selection::caret(header_end));
            self.moved(cx);
        } else {
            cx.notify();
        }
    }
}
