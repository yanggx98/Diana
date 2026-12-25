use super::*;

impl Editor {
    /// The `/query` the slash menu is open for, if it is.
    pub fn slash(&self) -> Option<&SlashTrigger> {
        self.slash.as_ref()
    }

    /// Where the open slash menu's `/` is on screen (window coordinates, from the last paint
    /// and the scroll movement since); the menu goes just below it.
    pub fn slash_anchor(&self) -> Option<gpui::Bounds<Pixels>> {
        let trigger = self.slash.as_ref()?;
        if let Some(pos) = self.slash_at_mouse {
            return Some(gpui::Bounds::new(pos, gpui::size(px(1.0), px(1.0))));
        }
        let layout = self.layout.as_ref()?;
        let bounds = self.last_bounds?;
        let moved = self
            .scroll
            .as_ref()
            .map_or(Pixels::ZERO, |s| s.offset().y - self.last_scroll_y);
        let at = layout.position_for_index(trigger.start);
        Some(gpui::Bounds::new(
            point(bounds.origin.x + at.x, bounds.origin.y + moved + at.y),
            gpui::size(px(1.0), layout.line_height_at(trigger.start)),
        ))
    }

    /// Window coordinates of the current caret, for anchoring floating popovers such as the emoji
    /// picker right beside the cursor.
    pub fn caret_anchor(&self) -> Option<gpui::Bounds<Pixels>> {
        let layout = self.layout.as_ref()?;
        let bounds = self.last_bounds?;
        let moved = self
            .scroll
            .as_ref()
            .map_or(Pixels::ZERO, |s| s.offset().y - self.last_scroll_y);
        let head = self.doc.selection().head;
        let at = layout.position_for_index(head);
        Some(gpui::Bounds::new(
            point(bounds.origin.x + at.x, bounds.origin.y + moved + at.y),
            gpui::size(px(1.0), layout.line_height_at(head)),
        ))
    }

    /// Recomputes the slash menu from the text and caret; tells listeners when it changed.
    /// Only in Live mode (Source mode has no spans), and never over a selection or while an
    /// input-method composition is open.
    pub fn set_slash_matcher(
        &mut self,
        matcher: fn(&SlashTrigger) -> bool,
        cx: &mut Context<Self>,
    ) {
        self.slash_has_matches = matcher;
        self.refresh_slash(cx);
    }

    pub fn refresh_slash(&mut self, cx: &mut Context<Self>) {
        let sel = self.doc.selection();
        let mut next = if self.marked_range.is_some() || !sel.is_empty() {
            None
        } else {
            self.spans().and_then(|spans| {
                slash::trigger(self.doc.text(), sel.head, &spans).filter(self.slash_has_matches)
            })
        };
        match (self.slash_dismissed, &next) {
            (Some(at), Some(t)) if t.start == at => next = None,
            (Some(_), _) => self.slash_dismissed = None,
            _ => {}
        }
        if next != self.slash {
            self.slash = next;
            self.slash_at_mouse = None;
            cx.emit(EditorEvent::Slash);
        }
        self.refresh_link_suggest(cx);
        self.refresh_quick_insert(cx);
        self.sync_selection_menu(cx);
    }

    /// Recomputes whether the caret is inside an open `{query` or `｛query` quick-insert trigger.
    pub fn refresh_quick_insert(&mut self, cx: &mut Context<Self>) {
        let enabled = cx.try_global::<QuickInsert>().is_none_or(|q| q.0.enabled);
        let sel = self.doc.selection();
        let mut next = if !enabled
            || self.slash.is_some()
            || self.link_suggest.is_some()
            || self.marked_range.is_some()
            || !sel.is_empty()
        {
            None
        } else {
            let spans = self.markdown_spans();
            quick_insert::trigger(self.doc.text(), &spans, sel.head)
        };
        match (self.quick_insert_dismissed, &next) {
            (Some(at), Some(t)) if t.range.start == at => next = None,
            (Some(_), _) => self.quick_insert_dismissed = None,
            _ => {}
        }
        if next != self.quick_insert {
            if next.is_none() {
                self.quick_insert_active = false;
            }
            self.quick_insert = next;
            cx.emit(EditorEvent::QuickInsert);
        }
    }

    /// The current quick-insert completion trigger, if any.
    pub fn quick_insert_trigger(&self) -> Option<&QuickInsertTrigger> {
        self.quick_insert.as_ref()
    }

    /// Tells the editor whether the host currently displays a quick-insert popup (so navigation
    /// keys are only intercepted while candidates are actually shown).
    pub fn set_quick_insert_active(&mut self, active: bool) {
        self.quick_insert_active = active && self.quick_insert.is_some();
    }

    /// Window coordinates of the active quick-insert trigger's opening brace, for anchoring the
    /// completion popup.
    pub fn quick_insert_anchor(&self) -> Option<gpui::Bounds<Pixels>> {
        let trigger = self.quick_insert.as_ref()?;
        let layout = self.layout.as_ref()?;
        let bounds = self.last_bounds?;
        let moved = self
            .scroll
            .as_ref()
            .map_or(Pixels::ZERO, |s| s.offset().y - self.last_scroll_y);
        let at = layout.position_for_index(trigger.range.start);
        Some(gpui::Bounds::new(
            point(bounds.origin.x + at.x, bounds.origin.y + moved + at.y),
            gpui::size(px(1.0), layout.line_height_at(trigger.range.start)),
        ))
    }

    /// Closes the quick-insert completion popup for its current trigger (as Escape does).
    pub fn close_quick_insert(&mut self, cx: &mut Context<Self>) {
        self.quick_insert_key(SlashKey::Close, cx);
    }

    pub(super) fn quick_insert_key(&mut self, key: SlashKey, cx: &mut Context<Self>) -> bool {
        if !self.quick_insert_active || self.quick_insert.is_none() {
            return false;
        }
        if key == SlashKey::Close {
            self.quick_insert_dismissed = self.quick_insert.as_ref().map(|t| t.range.start);
            self.quick_insert = None;
            self.quick_insert_active = false;
            cx.emit(EditorEvent::QuickInsert);
        } else {
            cx.emit(EditorEvent::QuickInsertKey(key));
        }
        true
    }

    /// Replaces the active `{query` trigger with `value` as one undo step.
    pub fn apply_quick_insert(&mut self, value: &str, cx: &mut Context<Self>) -> bool {
        let Some(trigger) = self.quick_insert.take() else {
            return false;
        };
        self.quick_insert_active = false;
        self.quick_insert_dismissed = None;
        let edit = quick_insert::apply_candidate(self.doc.text(), &trigger, value);
        self.edit(cx, |d, now| d.apply_edit(edit, now));
        true
    }

    /// Recomputes whether the caret is inside a `[[query` or `[label](query` link completion.
    pub fn refresh_link_suggest(&mut self, cx: &mut Context<Self>) {
        let sel = self.doc.selection();
        let mut next = if self.slash.is_some() || self.marked_range.is_some() || !sel.is_empty() {
            None
        } else {
            let spans = self.spans();
            let slice = spans.as_deref().map_or(&[][..], Vec::as_slice);
            link::link_trigger(self.doc.text(), slice, sel.head)
        };
        match (self.link_dismissed, &next) {
            (Some(at), Some(t)) if t.range.start == at => next = None,
            (Some(_), _) => self.link_dismissed = None,
            _ => {}
        }
        if next != self.link_suggest {
            if next.is_none() {
                self.link_suggest_active = false;
            }
            self.link_suggest = next;
            cx.emit(EditorEvent::LinkSuggest);
        }
    }

    /// The current note-link completion trigger, if any.
    pub fn link_trigger(&self) -> Option<&LinkTrigger> {
        self.link_suggest.as_ref()
    }

    /// Tells the editor whether the host currently displays a link completion popup (so navigation
    /// keys are only intercepted while a popup is actually open).
    pub fn set_link_suggest_active(&mut self, active: bool) {
        self.link_suggest_active = active && self.link_suggest.is_some();
    }

    /// Window coordinates of the active link trigger's start, for anchoring the completion popup.
    pub fn link_anchor(&self) -> Option<gpui::Bounds<Pixels>> {
        let trigger = self.link_suggest.as_ref()?;
        let layout = self.layout.as_ref()?;
        let bounds = self.last_bounds?;
        let moved = self
            .scroll
            .as_ref()
            .map_or(Pixels::ZERO, |s| s.offset().y - self.last_scroll_y);
        let at = layout.position_for_index(trigger.range.start);
        Some(gpui::Bounds::new(
            point(bounds.origin.x + at.x, bounds.origin.y + moved + at.y),
            gpui::size(px(1.0), layout.line_height_at(trigger.range.start)),
        ))
    }

    /// Closes the link completion popup for its current trigger (as Escape does).
    pub fn close_link_suggest(&mut self, cx: &mut Context<Self>) {
        self.link_suggest_key(SlashKey::Close, cx);
    }

    pub(super) fn link_suggest_key(&mut self, key: SlashKey, cx: &mut Context<Self>) -> bool {
        if !self.link_suggest_active || self.link_suggest.is_none() {
            return false;
        }
        if key == SlashKey::Close {
            self.link_dismissed = self.link_suggest.as_ref().map(|t| t.range.start);
            self.link_suggest = None;
            self.link_suggest_active = false;
            cx.emit(EditorEvent::LinkSuggest);
        } else {
            cx.emit(EditorEvent::LinkSuggestKey(key));
        }
        true
    }

    /// Replaces the active link trigger with a standard Markdown link to `rel_path` as one undo
    /// step.
    pub fn apply_link_completion(
        &mut self,
        title: &str,
        rel_path: &str,
        cx: &mut Context<Self>,
    ) -> bool {
        self.apply_link_completion_with_anchor(title, rel_path, None, cx)
    }

    /// Replaces the active link trigger with a standard Markdown link (with optional `#anchor`
    /// and honoring any `|label` alias in the trigger) as one undo step.
    pub fn apply_link_completion_with_anchor(
        &mut self,
        title: &str,
        rel_path: &str,
        anchor: Option<&str>,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(trigger) = self.link_suggest.take() else {
            return false;
        };
        self.link_suggest_active = false;
        self.link_dismissed = None;
        let edit = link::apply_link_completion_with_anchor(
            self.doc.text(),
            &trigger,
            title,
            rel_path,
            anchor,
        );
        self.edit(cx, |d, now| d.apply_edit(edit, now));
        true
    }

    /// Applies byte-exact link rewrites (e.g. after renaming a linked note) to the open document.
    pub fn apply_link_rewrites(
        &mut self,
        rewrites: &[link::LinkRewrite],
        cx: &mut Context<Self>,
    ) -> bool {
        if rewrites.is_empty() {
            return false;
        }
        let updated = link::apply_link_rewrites(self.doc.text(), rewrites);
        let len = self.doc.text().len();
        let caret = self.doc.selection().head.min(updated.len());
        let edit = diana_core::FormatEdit {
            range: 0..len,
            replacement: updated,
            selection: diana_core::Selection::caret(caret),
        };
        self.edit(cx, |d, now| d.apply_edit(edit, now));
        true
    }

    /// Closes the slash menu for its `/` (as Escape does), e.g. when the window loses the focus.
    pub fn close_slash(&mut self, cx: &mut Context<Self>) {
        self.slash_key(SlashKey::Close, cx);
    }

    /// Passes `key` to the slash menu when it is open. Returns whether it was taken.
    pub(super) fn slash_key(&mut self, key: SlashKey, cx: &mut Context<Self>) -> bool {
        if self.slash.is_none() {
            return false;
        }
        if key == SlashKey::Close {
            self.slash_dismissed = if self.slash_at_mouse.is_some() {
                None
            } else {
                self.slash.as_ref().map(|t| t.start)
            };
            self.slash = None;
            self.slash_at_mouse = None;
            cx.emit(EditorEvent::Slash);
            cx.notify();
        } else {
            cx.emit(EditorEvent::SlashKey(key));
        }
        true
    }

    /// Runs a slash command on the open menu's `/query`: it is replaced by what the command
    /// writes, as one undo step. For [`SlashAction::Emoji`] only the `/query` is removed (the
    /// caller then opens the picker). Returns whether anything was done.
    pub fn run_slash(&mut self, action: SlashAction, cx: &mut Context<Self>) -> bool {
        let Some(trigger) = self.slash.clone() else {
            return false;
        };
        let caret = self.doc.selection().head;
        if action == SlashAction::FormatSpacing {
            self.slash = None;
            self.slash_at_mouse = None;
            cx.emit(EditorEvent::Slash);
            self.sync_selection_menu(cx);
            self.format_spacing(cx);
            return true;
        }
        if matches!(
            action,
            SlashAction::Date | SlashAction::Time | SlashAction::DateTime
        ) {
            let qctx = self.quick_insert_context(cx);
            let replacement = match action {
                SlashAction::Date => qctx.format_date(),
                SlashAction::Time => qctx.format_time(),
                SlashAction::DateTime => qctx.format_datetime(),
                _ => unreachable!(),
            };
            let end = trigger.start + replacement.len();
            let edit = diana_core::FormatEdit {
                range: trigger.start..caret,
                replacement,
                selection: Selection::caret(end),
            };
            self.edit(cx, |d, now| d.apply_edit(edit, now));
            return true;
        }
        if matches!(
            action,
            SlashAction::Emoji
                | SlashAction::Drawing
                | SlashAction::Attachment
                | SlashAction::Properties
        ) {
            if trigger.start < caret {
                self.edit(cx, |d, now| {
                    d.replace(trigger.start..caret, "", diana_core::EditKind::Other, now)
                });
            } else {
                self.slash = None;
                self.slash_at_mouse = None;
                cx.emit(EditorEvent::Slash);
                self.sync_selection_menu(cx);
                cx.notify();
            }
            return true;
        }
        let Some(edit) = slash::apply(self.doc.text(), &trigger, caret, action) else {
            return false;
        };
        let prev_total = self.layout.as_ref().map(|l| l.total_height);
        let old_line_h = self
            .layout
            .as_ref()
            .and_then(|l| l.line_for_index(trigger.start).map(|i| l.lines[i].height))
            .unwrap_or(px(28.0));
        let edit_start = edit.range.start;
        let edit_len = edit.replacement.len();
        if action == SlashAction::LinkCard {
            self.card_editing.insert(edit_start);
            self.card_edit_rev += 1;
        }
        self.edit(cx, |d, now| d.apply_edit(edit, now));
        if self.live && action.is_block() {
            let style = cx
                .try_global::<BlockAnim>()
                .map_or_else(BlockAnimStyle::default, |b| b.0);
            let text = self.doc.text();
            let spawn_start = if action == SlashAction::Divider {
                let end = (edit_start + edit_len).min(text.len());
                let dash = text
                    .get(edit_start..end)
                    .and_then(|s| s.find("---"))
                    .unwrap_or(0);
                motion::line_range(text, (edit_start + dash).min(text.len())).start
            } else {
                motion::line_range(text, edit_start.min(text.len())).start
            };
            let kind = match action {
                SlashAction::Callout
                | SlashAction::CodeBlock
                | SlashAction::Mermaid
                | SlashAction::PlantUml
                | SlashAction::Math
                | SlashAction::LinkCard
                | SlashAction::Table => block_anim::SpawnKind::Container,
                SlashAction::Divider => block_anim::SpawnKind::Rule,
                _ => block_anim::SpawnKind::InlineBlock,
            };
            self.anim.borrow_mut().block_spawn =
                block_anim::BlockSpawn::new(spawn_start, kind, prev_total, old_line_h, style);
        }
        true
    }
}
