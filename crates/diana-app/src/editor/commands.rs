use super::*;

/// Spaces inserted by Tab.
const TAB: &str = "    ";

impl Editor {
    /// Replaces a raw byte range (such as a front matter edit) as one undo step while keeping the
    /// caret anchored to the same spot in the visible body.
    pub fn replace_raw_range(
        &mut self,
        range: Range<usize>,
        replacement: &str,
        cx: &mut Context<Self>,
    ) {
        let sel = self.doc.selection();
        let old_end = range.end;
        let delta = replacement.len() as isize - (range.end - range.start) as isize;
        self.marked_range = None;
        self.doc.replace(
            range,
            replacement,
            diana_core::EditKind::Other,
            Instant::now(),
        );
        let len = self.doc.text().len();
        let shift = |pos: usize| {
            if pos >= old_end {
                ((pos as isize) + delta).clamp(0, len as isize) as usize
            } else {
                pos.min(len)
            }
        };
        self.doc.set_selection(Selection {
            anchor: shift(sel.anchor),
            head: shift(sel.head),
        });
        self.clamp_selection_to_visible();
        self.changed(cx);
    }

    pub(super) fn callout_title_at(&self, at: usize) -> Option<(usize, Range<usize>)> {
        if !self.live {
            return None;
        }
        let line = motion::line_range(self.doc.text(), at);
        let title = diana_core::callout::title_range(&self.doc.text()[line.clone()])?;
        self.spans()?
            .iter()
            .any(|span| span.range.start == line.start && span.callout.is_some())
            .then_some((line.start, line.start + title.start..line.end))
    }

    /// For a blockquote (or callout body) line in Live mode, returns `(line_start, content_range)`
    /// where `content_range` begins right after the hidden leading `> ` / `>> ` marker(s).
    pub(super) fn quote_content_at(&self, index: usize) -> Option<(usize, Range<usize>)> {
        if !self.live || self.callout_title_at(index).is_some() {
            return None;
        }
        let text = self.doc.text();
        let line = motion::line_range(text, index);
        let spans = self.spans()?;
        let content_start = spans
            .iter()
            .filter(|span| {
                matches!(span.kind, markdown::SpanKind::BlockQuote { .. })
                    && span.range.start <= line.end
                    && line.start <= span.range.end
            })
            .flat_map(|span| span.markers.iter())
            .find_map(|marker| {
                (marker.range.start >= line.start && marker.range.end <= line.end)
                    .then_some(marker.range.end)
            })?;
        Some((line.start, content_start..line.end))
    }

    /// Backspace inside an empty fenced code block deletes both the opening and closing fences
    /// together, leaving an empty line at the block's start with a delete animation.
    pub(super) fn backspace_empty_code_block(&mut self, cx: &mut Context<Self>) -> bool {
        let selection = self.doc.selection();
        if !self.live || !selection.is_empty() {
            return false;
        }
        let head = selection.head;
        let Some(span_range) = self.spans().and_then(|spans| {
            spans
                .iter()
                .find(|s| {
                    s.kind == markdown::SpanKind::CodeBlock
                        && head >= s.range.start
                        && head <= s.range.end
                })
                .map(|s| s.range.clone())
        }) else {
            return false;
        };
        let text = self.doc.text();
        let start = span_range.start;
        let block_end = text[start..span_range.end].trim_end_matches('\n').len() + start;
        let block = &text[start..block_end];
        let Some(first_nl) = block.find('\n') else {
            return false;
        };
        let open_end = start + first_nl;
        let close_rel = block.rfind('\n').map_or(0, |i| i + 1);
        let close_start = start + close_rel;
        if close_start <= open_end {
            return false;
        }
        let open_trimmed = block[..first_nl].trim_start();
        let fence_char = if open_trimmed.starts_with("```") {
            '`'
        } else if open_trimmed.starts_with("~~~") {
            '~'
        } else {
            return false;
        };
        let close_trimmed = block[close_rel..].trim();
        if close_trimmed.len() < 3 || !close_trimmed.chars().all(|c| c == fence_char) {
            return false;
        }
        // Only trigger when the caret is in the body (or at the very start of the opening fence)
        // so Backspace on the language tag still edits the language normally.
        if !(head == start || (head > open_end && head <= close_start)) {
            return false;
        }
        let body = &text[open_end + 1..close_start];
        if !body.trim().is_empty() {
            return false;
        }
        let pending_delete = self.capture_block_delete_range(start, block_end, true, cx);
        self.edit(cx, |d, now| {
            d.replace(start..block_end, "", diana_core::EditKind::Delete, now);
            d.set_selection(Selection::caret(start));
        });
        self.install_block_delete(pending_delete);
        true
    }

    pub(super) fn backspace_list_or_code(&mut self, cx: &mut Context<Self>) -> bool {
        if !self.live {
            return false;
        }
        let Some(edit) =
            diana_core::list_edit::backspace_edit(self.doc.text(), self.doc.selection())
        else {
            return false;
        };
        self.edit(cx, |d, now| {
            d.replace(
                edit.range,
                &edit.replacement,
                diana_core::EditKind::Other,
                now,
            );
            d.set_selection(edit.selection);
        });
        true
    }

    pub(super) fn backspace_quote_prefix(&mut self, cx: &mut Context<Self>) -> bool {
        let selection = self.doc.selection();
        if !selection.is_empty() {
            return false;
        }
        let Some((line, content)) = self.quote_content_at(selection.head) else {
            return false;
        };
        if selection.head != content.start {
            return false;
        }
        let prefix = &self.doc.text()[line..content.start];
        let Some(gt) = prefix.rfind('>') else {
            return false;
        };
        let remove = if prefix[..gt].contains('>') {
            // Nested quote: peel one `>` level while keeping a space after the outer `>`.
            if prefix[..gt].ends_with('>') {
                (line + gt)..(line + gt + 1)
            } else {
                (line + gt)..content.start
            }
        } else {
            line..content.start
        };
        self.edit(cx, |d, now| {
            d.replace(remove, "", diana_core::EditKind::Delete, now)
        });
        true
    }

    pub(super) fn clamp_callout_selection(&mut self) {
        let selection = self.doc.selection();
        if !selection.is_empty() && selection.range() == (0..self.doc.text().len()) {
            return;
        }
        let Some((line, content)) = self
            .callout_title_at(selection.head)
            .or_else(|| self.quote_content_at(selection.head))
        else {
            return;
        };
        if (line..=content.end).contains(&selection.anchor)
            && selection.range().start < content.start
        {
            self.doc.set_selection(Selection {
                head: selection.head.max(content.start),
                anchor: selection.anchor.max(content.start),
            });
        }
    }

    pub(super) fn prepare_callout_input<'a>(
        &self,
        range: &mut Range<usize>,
        text: &'a str,
    ) -> (std::borrow::Cow<'a, str>, usize) {
        if range.start < range.end && *range == (0..self.doc.text().len()) {
            return (text.into(), 0);
        }
        let Some((line, title)) = self
            .callout_title_at(range.start)
            .filter(|(_, title)| range.end <= title.end)
        else {
            return (text.into(), 0);
        };
        range.start = range.start.max(title.start);
        range.end = range.end.max(range.start);
        let mut text = if text.contains(['\r', '\n']) {
            text.replace("\r\n", " ").replace(['\r', '\n'], " ").into()
        } else {
            std::borrow::Cow::Borrowed(text)
        };
        let needs_separator = !text.is_empty()
            && range.start == title.start
            && !self.doc.text()[line..title.start].ends_with(char::is_whitespace);
        if needs_separator {
            text.to_mut().insert(0, ' ');
        }
        (text, usize::from(needs_separator))
    }

    pub(super) fn delete_pair(
        &self,
        backward: bool,
        cx: &App,
    ) -> Option<diana_core::typing::DeletePair> {
        let sel = self.doc.selection();
        if !self.live
            || !sel.is_empty()
            || self.marked_range.is_some()
            || cx.try_global::<SmartDelete>().is_some_and(|v| !v.0)
        {
            return None;
        }
        diana_core::typing::delete_pair(self.doc.text(), &self.spans()?, sel.head, backward)
    }

    pub(super) fn try_delete_pair(&mut self, backward: bool, cx: &mut Context<Self>) -> bool {
        let Some(pair) = self.delete_pair(backward, cx) else {
            return false;
        };
        let edit = pair.edit(self.doc.text(), self.doc.selection().head);
        self.edit(cx, |doc, now| doc.apply_edit(edit, now));
        true
    }

    pub(super) fn delete_in_callout_title(
        &mut self,
        step: fn(&str, usize) -> usize,
        allow_delete_empty: bool,
        cx: &mut Context<Self>,
    ) -> bool {
        let selection = self.doc.selection();
        let Some((line, title)) = self.callout_title_at(selection.head) else {
            return false;
        };
        let mut range = selection.range();
        if range.start < line
            || range.end > title.end
            || (!range.is_empty() && range == (0..self.doc.text().len()))
        {
            return false;
        }
        if allow_delete_empty && range.is_empty() && selection.head == title.start {
            let text = self.doc.text();
            if text[title.clone()].trim().is_empty()
                && let Some(span_end) = self.spans().and_then(|spans| {
                    spans
                        .iter()
                        .find(|s| s.range.start == line && s.callout.is_some())
                        .map(|s| s.range.end)
                })
            {
                let block_end = text[line..span_end].trim_end_matches('\n').len() + line;
                let body = text.get(title.end..block_end).unwrap_or("");
                let body_empty = body
                    .lines()
                    .all(|l| l.trim().trim_start_matches('>').trim().is_empty());
                if body_empty {
                    let pending_delete = self.capture_block_delete_range(line, block_end, true, cx);
                    self.callout_folds.remove(&line);
                    self.callout_fold_rev = self.callout_fold_rev.wrapping_add(1);
                    self.edit(cx, |d, now| {
                        d.replace(line..block_end, "", diana_core::EditKind::Delete, now);
                        d.set_selection(Selection::caret(line));
                    });
                    self.install_block_delete(pending_delete);
                    return true;
                }
            }
        }
        if range.is_empty() {
            let other = step(self.doc.text(), selection.head).clamp(title.start, title.end);
            range = other.min(selection.head)..other.max(selection.head);
        }
        range.start = range.start.max(title.start);
        if !range.is_empty() {
            self.edit(cx, |d, now| {
                d.replace(range, "", diana_core::EditKind::Delete, now)
            });
        }
        true
    }

    pub(super) fn enter_callout_body(&mut self, cx: &mut Context<Self>) -> bool {
        let selection = self.doc.selection();
        let Some((line, title)) = self.callout_title_at(selection.head) else {
            return false;
        };
        if selection.range().start < line || selection.range().end > title.end {
            return false;
        }
        let has_body = self.spans().is_some_and(|spans| {
            spans.iter().any(|span| {
                span.range.start == line && span.callout.is_some() && span.range.end > title.end + 1
            })
        });
        self.unmark();
        if has_body {
            let text = self.doc.text();
            let start = title.end + 1;
            let body = &text[motion::line_range(text, start)];
            let trimmed = body.trim_start_matches([' ', '\t']);
            let content = trimmed
                .strip_prefix('>')
                .map_or(body, |rest| rest.strip_prefix(' ').unwrap_or(rest));
            self.doc
                .set_selection(Selection::caret(start + body.len() - content.len()));
            self.start_callout_fold_anim(line, false);
            self.callout_folds.insert(line, false);
            self.callout_fold_rev = self.callout_fold_rev.wrapping_add(1);
            self.moved(cx);
        } else {
            self.edit(cx, |d, now| {
                d.replace(
                    title.end..title.end,
                    "\n> ",
                    diana_core::EditKind::Other,
                    now,
                )
            });
            self.flush_auto_space_if_left(cx);
        }
        true
    }

    /// Runs an edit on the document.
    pub(crate) fn edit(&mut self, cx: &mut Context<Self>, f: impl FnOnce(&mut Document, Instant)) {
        // whatever is done to the text from a picture happens on a new line below it
        self.open_line_below_picture();
        self.ensure_body_line_after_front_matter();
        self.marked_range = None;
        f(&mut self.doc, Instant::now());
        self.changed(cx);
    }

    /// Moves the caret to the next (previous) table cell when it is in a table. Returns whether
    /// it was in a table at all (Tab then does nothing else).
    pub(super) fn table_tab(&mut self, back: bool, cx: &mut Context<Self>) -> bool {
        let head = self.doc.selection().head;
        let Some(layout) = self.layout.as_ref().filter(|l| l.on_table(head)) else {
            return false;
        };
        let target = layout.table_tab(head, back);
        let prev_cell = layout.table_cell_range_at(head);
        match target {
            Some(to) => {
                let prev_line = line_index_at(self.doc.text(), head);
                let next_line = line_index_at(self.doc.text(), to);
                self.doc.set_selection(Selection::caret(to));
                if prev_line == next_line
                    && self.auto_space_line == Some(prev_line)
                    && let Some(cell_range) = prev_cell
                {
                    self.auto_space_line = None;
                    if !self.flush_auto_space_range(cell_range, cx) {
                        self.moved(cx);
                    }
                } else {
                    self.moved(cx);
                }
            }
            // Tab in the last cell of the last row adds a row
            None if !back => {
                self.table_op(TableOp::AppendRow, cx);
                self.flush_auto_space_if_left(cx);
            }
            None => {}
        }
        true
    }

    /// Whether the caret is in a cell of a rendered table.
    pub(crate) fn in_table_cell(&self) -> bool {
        let head = self.doc.selection().head;
        self.layout.as_ref().is_some_and(|l| l.on_table_cell(head))
    }

    /// Applies a structural edit (rows, columns, alignment) to the table the caret is in, as
    /// one undo step. Returns whether there was a table and the edit made sense there.
    pub fn table_op(&mut self, op: TableOp, cx: &mut Context<Self>) -> bool {
        let Some(spans) = self.spans() else {
            return false;
        };
        let Some(edit) = table_edit::apply(self.doc.text(), &spans, self.doc.selection().head, op)
        else {
            return false;
        };
        let pending_delete = (op == TableOp::DeleteTable)
            .then(|| self.capture_block_delete_range(edit.range.start, edit.range.end, false, cx))
            .flatten();
        let prev_version = self.version;
        self.edit(cx, |d, now| d.apply_edit(edit, now));
        if self.version != prev_version {
            self.install_block_delete(pending_delete);
        }
        true
    }

    /// Enter in a table cell: moves to the same column of the next row, exits the table on the
    /// last cell of the last row, or inserts a row below on earlier columns of the last row.
    /// Returns whether the caret was in a table.
    pub(super) fn table_enter(&mut self, cx: &mut Context<Self>) -> bool {
        let head = self.doc.selection().head;
        if !self.layout.as_ref().is_some_and(|l| l.on_table_cell(head)) {
            return false;
        }
        let Some(spans) = self.spans() else {
            return false;
        };
        match table_edit::enter(self.doc.text(), &spans, head) {
            Some(table_edit::TableAction::Move(to)) => {
                self.doc.set_selection(Selection::caret(to));
                self.moved(cx);
                true
            }
            Some(table_edit::TableAction::Edit(edit)) => {
                self.edit(cx, |d, now| d.apply_edit(edit, now));
                self.flush_auto_space_if_left(cx);
                true
            }
            Some(table_edit::TableAction::Stay) => true,
            None => false,
        }
    }

    /// Backspace with an empty selection in a table cell: deletes an empty body row in one step
    /// and moves to the previous cell, or steps to the previous cell at cell start without
    /// breaking table pipe syntax.
    pub(super) fn table_backspace(&mut self, cx: &mut Context<Self>) -> bool {
        let sel = self.doc.selection();
        if !self.live || !sel.is_empty() || self.marked_range.is_some() {
            return false;
        }
        let head = sel.head;
        if !self.layout.as_ref().is_some_and(|l| l.on_table_cell(head)) {
            return false;
        }
        let Some(spans) = self.spans() else {
            return false;
        };
        match table_edit::backspace(self.doc.text(), &spans, head) {
            Some(table_edit::TableAction::Move(to)) => {
                self.doc.set_selection(Selection::caret(to));
                self.moved(cx);
                true
            }
            Some(table_edit::TableAction::Edit(edit)) => {
                self.auto_space_line = None;
                self.edit(cx, |d, now| d.apply_edit(edit, now));
                true
            }
            Some(table_edit::TableAction::Stay) => true,
            None => false,
        }
    }

    /// Tab: next cell in a table, indents list lines (or selected lines in Source mode), anywhere
    /// else inserts spaces.
    pub(super) fn tab(&mut self, cx: &mut Context<Self>) {
        if self.slash_key(SlashKey::Accept, cx)
            || self.link_suggest_key(SlashKey::Accept, cx)
            || self.quick_insert_key(SlashKey::Accept, cx)
        {
            return;
        }
        if self.table_tab(false, cx) {
            cx.emit(EditorEvent::TypeSound(TypeSoundKind::Space));
            return;
        }
        self.unmark();
        if self.doc.selection().is_empty() {
            let head = self.doc.selection().head;
            let spans = self.spans().unwrap_or_default();
            if let Some(target) = diana_core::typing::tab_out_target(self.doc.text(), &spans, head)
            {
                self.doc.set_selection(Selection::caret(target));
                self.moved(cx);
                cx.emit(EditorEvent::TypeSound(TypeSoundKind::Space));
                return;
            }
        }
        if self.doc.indent(false, Instant::now())
            || (!self.live
                && !self.doc.selection().is_empty()
                && self.doc.indent_lines(false, Instant::now()))
        {
            self.changed(cx);
        } else {
            self.edit(cx, |d, now| d.insert(TAB, now));
        }
        cx.emit(EditorEvent::TypeSound(TypeSoundKind::Space));
    }

    /// Shift+Tab: previous cell in a table, outdents list lines (or arbitrary lines in Source
    /// mode), does nothing elsewhere.
    pub(super) fn outdent(&mut self, cx: &mut Context<Self>) {
        if self.table_tab(true, cx) {
            cx.emit(EditorEvent::TypeSound(TypeSoundKind::Space));
            return;
        }
        self.unmark();
        if self.doc.indent(true, Instant::now())
            || (!self.live
                && !self.doc.selection().is_empty()
                && self.doc.indent_lines(true, Instant::now()))
        {
            self.changed(cx);
            cx.emit(EditorEvent::TypeSound(TypeSoundKind::Space));
        }
    }

    pub(super) fn undo(&mut self, _: &Undo, _: &mut Window, cx: &mut Context<Self>) {
        self.marked_range = None;
        self.auto_space_line = None;
        self.anim.borrow_mut().block_spawn = None;
        if let Some(range) = self.doc.undo_range() {
            self.changed(cx);
            self.anim.borrow_mut().edit_flash = Some(scroll::EditFlash::new(range, Instant::now()));
        }
    }

    pub(super) fn redo(&mut self, _: &Redo, _: &mut Window, cx: &mut Context<Self>) {
        self.marked_range = None;
        self.auto_space_line = None;
        self.anim.borrow_mut().block_spawn = None;
        if let Some(range) = self.doc.redo_range() {
            self.changed(cx);
            self.anim.borrow_mut().edit_flash = Some(scroll::EditFlash::new(range, Instant::now()));
        }
    }

    pub(super) fn record_auto_space_line(&mut self) {
        if self.live && self.marked_range.is_none() {
            self.auto_space_line = Some(line_index_at(self.doc.text(), self.doc.selection().head));
        }
    }

    /// Formats CJK ↔ ASCII spacing in `range` while preserving the current selection (shifted by
    /// any inserted spaces). Returns `true` when the document changed.
    pub(super) fn flush_auto_space_range(
        &mut self,
        range: Range<usize>,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.live
            || self.marked_range.is_some()
            || range.is_empty()
            || !cx.try_global::<AutoSpace>().is_none_or(|a| a.0)
        {
            return false;
        }
        let Some(spans) = self.spans() else {
            return false;
        };
        let Some(spaced) = diana_core::spacing::format_spacing(
            self.doc.text(),
            &spans,
            Selection {
                anchor: range.start,
                head: range.end,
            },
        ) else {
            return false;
        };
        let sel = self.doc.selection();
        let start = spaced.edit.range.start;
        let end = spaced.edit.range.end;
        let delta = spaced.insertions;
        let new_end = start + spaced.edit.replacement.len();
        let shift = |pos: usize| {
            if pos >= end {
                pos + delta
            } else if pos <= start {
                pos
            } else {
                (pos + delta).min(new_end)
            }
        };
        let new_sel = Selection {
            anchor: shift(sel.anchor),
            head: shift(sel.head),
        };
        self.doc.replace(
            spaced.edit.range,
            &spaced.edit.replacement,
            diana_core::EditKind::Other,
            Instant::now(),
        );
        self.doc.set_selection(new_sel);
        self.changed(cx);
        true
    }

    /// If the caret has moved off the previously edited line, formats that line's CJK ↔ ASCII
    /// spacing. Returns `true` when the document was updated.
    pub(super) fn flush_auto_space_if_left(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(prev_line) = self.auto_space_line else {
            return false;
        };
        let now_line = line_index_at(self.doc.text(), self.doc.selection().head);
        if now_line == prev_line {
            return false;
        }
        self.auto_space_line = None;
        let Some(range) = line_byte_range(self.doc.text(), prev_line) else {
            return false;
        };
        self.flush_auto_space_range(range, cx)
    }

    // ---- mouse -------------------------------------------------------------------------

    /// Applies a toolbar format to the selection (one undo step).
    pub fn apply_format(&mut self, format: diana_core::Format, cx: &mut Context<Self>) {
        self.edit(cx, |d, now| d.apply_format(format, now));
    }

    /// Formats CJK ↔ ASCII letter/digit spacing in the selection (or the whole note when the
    /// selection is empty) as one undo step. Returns the number of spaces inserted.
    pub fn format_spacing(&mut self, cx: &mut Context<Self>) -> usize {
        self.auto_space_line = None;
        let spans = self
            .spans()
            .unwrap_or_else(|| Rc::new(markdown::parse(self.doc.text())));
        let Some(res) =
            diana_core::spacing::format_spacing(self.doc.text(), &spans, self.doc.selection())
        else {
            return 0;
        };
        let insertions = res.insertions;
        self.edit(cx, |d, now| {
            d.replace(
                res.edit.range,
                &res.edit.replacement,
                diana_core::EditKind::Other,
                now,
            );
            d.set_selection(res.edit.selection);
        });
        insertions
    }

    /// Inserts `text` over the selection as its own undo step (an emoji from the picker, say).
    /// Does nothing and returns `false` while an input-method composition is open, so the
    /// composition is never torn apart.
    pub fn insert_text(&mut self, text: &str, cx: &mut Context<Self>) -> bool {
        if self.marked_range.is_some() || text.is_empty() {
            return false;
        }
        let mut range = self.doc.selection().range();
        let (text, _) = self.prepare_callout_input(&mut range, text);
        self.edit(cx, |d, now| {
            d.replace(range, &text, diana_core::EditKind::Other, now)
        });
        true
    }

    pub(super) fn apply_format_edit(
        &mut self,
        edit: diana_core::FormatEdit,
        cx: &mut Context<Self>,
    ) {
        self.unmark();
        self.doc.apply_edit(edit, Instant::now());
        self.changed(cx);
    }
}

pub(super) fn line_index_at(text: &str, byte: usize) -> usize {
    let byte = byte.min(text.len());
    text.as_bytes()[..byte]
        .iter()
        .filter(|&&b| b == b'\n')
        .count()
}

fn line_byte_range(text: &str, line_index: usize) -> Option<Range<usize>> {
    let mut start = 0usize;
    for (i, line) in text.split('\n').enumerate() {
        if i == line_index {
            return Some(start..start + line.len());
        }
        start += line.len() + 1;
    }
    None
}
