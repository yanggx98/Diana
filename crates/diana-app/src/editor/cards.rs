use super::*;

impl Editor {
    /// Configures the vault root and DB used by link card caching.
    pub fn set_card_vault(
        &mut self,
        vault_root: Option<std::path::PathBuf>,
        db: Option<diana_core::VaultDb>,
        cx: &mut Context<Self>,
    ) {
        self.cards.borrow_mut().set_vault(vault_root, db);
        self.queue_card_metadata(cx);
        cx.notify();
    }

    /// Enables or disables background network fetching for link cards.
    pub fn set_card_fetch_enabled(&mut self, enabled: bool, cx: &mut Context<Self>) {
        self.cards.borrow_mut().set_allow_network(enabled);
        if enabled {
            self.queue_card_metadata(cx);
        }
        cx.notify();
    }

    /// Clears all cached link card images and metadata rows for the current vault.
    pub fn clear_card_cache(&mut self, cx: &mut Context<Self>) {
        let (root, db) = {
            let store = self.cards.borrow();
            (store.vault_root.clone(), store.db.clone())
        };
        if let Some(root) = root {
            crate::link_card::clear_cache(&root, db.as_ref());
        }
        self.cards.borrow_mut().reset_cache();
        cx.notify();
    }

    /// Where and for which card block a right-click context menu was requested.
    /// Parsed link card for top-level block `index`, if it is a ` ```card ` block.
    pub fn card_for_block(&self, index: usize) -> Option<diana_core::card::CardBlock> {
        let blocks = self.blocks()?;
        let block = blocks.get(index)?;
        self.card_at_offset(block.range.start)
    }

    /// Finds the ` ```card ` block starting at `start` in the current note.
    pub fn card_at_offset(&self, start: usize) -> Option<diana_core::card::CardBlock> {
        let (spans, blocks) = (self.spans()?, self.blocks()?);
        let text = self.doc.text();
        spans.iter().find_map(|s| {
            let c = diana_core::card::extract(text, s, &blocks)?;
            (c.range.start == start).then_some(c)
        })
    }

    /// Expands the ` ```card ` block at `start` into editable source and places the caret inside.
    pub fn edit_card_source(&mut self, start: usize, cx: &mut Context<Self>) {
        let Some(card) = self.card_at_offset(start) else {
            return;
        };
        if self.card_editing.insert(start) {
            self.card_edit_rev += 1;
        }
        self.doc
            .set_selection(Selection::caret(card.body_range.start));
        self.moved(cx);
    }

    /// Re-fetches web metadata for the card at `start` (overwriting existing fields on success).
    pub fn refresh_card(&mut self, start: usize, cx: &mut Context<Self>) {
        let Some(card) = self.card_at_offset(start) else {
            return;
        };
        let url = card.data.url.clone();
        if !self.cards.borrow_mut().start_meta(&url, true) {
            return;
        }
        self.spawn_card_meta_fetch(url, true, cx);
        cx.notify();
    }

    /// Sets or clears (`None`) the per-card `style:` override on the card at `start`.
    pub fn set_card_style(
        &mut self,
        start: usize,
        style: Option<diana_core::card::CardStyle>,
        cx: &mut Context<Self>,
    ) {
        let Some(card) = self.card_at_offset(start) else {
            return;
        };
        let edit = diana_core::card::set_style_edit(self.doc.text(), &card, style);
        self.apply_format_edit(edit, cx);
    }

    /// Converts the card block at `start` back into a standard `[title](url)` link.
    pub fn convert_card_to_link(&mut self, start: usize, cx: &mut Context<Self>) {
        let Some(card) = self.card_at_offset(start) else {
            return;
        };
        let edit = diana_core::card::to_plain_link_edit(&card);
        self.apply_format_edit(edit, cx);
    }

    /// Deletes the entire card block at `start` as one undo step.
    pub fn delete_card(&mut self, start: usize, cx: &mut Context<Self>) {
        let Some(card) = self.card_at_offset(start) else {
            return;
        };
        let pending_delete =
            self.capture_block_delete_range(card.range.start, card.range.end, false, cx);
        let text = self.doc.text();
        let end = if text.as_bytes().get(card.range.end) == Some(&b'\n') {
            card.range.end + 1
        } else {
            card.range.end
        };
        self.doc.replace(
            card.range.start..end,
            "",
            diana_core::EditKind::Other,
            Instant::now(),
        );
        self.doc.set_selection(Selection::caret(card.range.start));
        self.changed(cx);
        self.install_block_delete(pending_delete);
    }

    pub(super) fn sync_card_editing(&mut self) {
        if self.card_editing.is_empty() {
            return;
        }
        let sel = self.doc.selection().range();
        let (Some(spans), Some(blocks)) = (self.spans(), self.blocks()) else {
            self.card_editing.clear();
            self.card_edit_rev += 1;
            return;
        };
        let text = self.doc.text();
        let before = self.card_editing.len();
        self.card_editing.retain(|&start| {
            spans.iter().any(|s| {
                if s.range.start != start {
                    return false;
                }
                let Some(card) = diana_core::card::extract(text, s, &blocks) else {
                    return false;
                };
                // Keep expanded while selection touches the block interior (or non-empty overlap).
                sel.start <= card.range.end && sel.end >= card.range.start
            })
        });
        if self.card_editing.len() != before {
            self.card_edit_rev += 1;
        }
    }

    fn selected_card_start(&self) -> Option<usize> {
        if !self.live || !self.doc.selection().is_empty() {
            return None;
        }
        let head = self.doc.selection().head;
        self.layout.as_ref()?.card_at_start(head).map(|c| c.start)
    }

    pub(super) fn delete_selected_card(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(start) = self.selected_card_start() else {
            return false;
        };
        self.delete_card(start, cx);
        true
    }

    pub(super) fn open_line_below_card(&mut self) -> bool {
        let Some(start) = self.selected_card_start() else {
            return false;
        };
        let Some(card) = self.card_at_offset(start) else {
            return false;
        };
        let at = card.range.end;
        self.doc
            .replace(at..at, "\n", diana_core::EditKind::Other, Instant::now());
        self.doc.set_selection(Selection::caret(at + 1));
        true
    }

    pub(super) fn press_card(
        &mut self,
        position: Point<Pixels>,
        secondary: bool,
        cx: &mut Context<Self>,
    ) -> bool {
        let (Some(bounds), Some(layout)) = (self.last_bounds, self.layout.as_ref()) else {
            return false;
        };
        let local = position - bounds.origin;
        let Some(cbox) = layout.card_box_at(local) else {
            return false;
        };
        let start = cbox.start;
        if secondary {
            if let Some(card) = self.card_at_offset(start)
                && card.data.is_http()
            {
                cx.open_url(&card.data.url);
            }
            return true;
        }
        self.doc.set_selection(Selection::caret(start));
        self.moved(cx);
        true
    }

    pub(crate) fn queue_card_images(&mut self, urls: Vec<String>, cx: &mut Context<Self>) {
        let root = self.cards.borrow().vault_root.clone();
        let Some(root) = root else {
            return;
        };
        for url in urls {
            let root = root.clone();
            let u = url.clone();
            let task = cx
                .background_executor()
                .spawn(async move { crate::link_card::download_image_to_cache(&root, &u) });
            cx.spawn(async move |this, cx| {
                let result = task.await;
                let _ = this.update(cx, |editor, cx| {
                    editor.cards.borrow_mut().finish_image(url, result);
                    cx.notify();
                });
            })
            .detach();
        }
    }

    pub(super) fn queue_card_metadata(&mut self, cx: &mut Context<Self>) {
        if !self.live {
            return;
        }
        let (Some(spans), Some(blocks)) = (self.spans(), self.blocks()) else {
            return;
        };
        let text = self.doc.text();
        let mut to_fetch = Vec::new();
        for span in spans.iter() {
            let Some(card) = diana_core::card::extract(text, span, &blocks) else {
                continue;
            };
            if self.card_editing.contains(&card.range.start) || !card.data.needs_metadata() {
                continue;
            }
            if self.cards.borrow_mut().start_meta(&card.data.url, false) {
                to_fetch.push(card.data.url);
            }
        }
        for url in to_fetch {
            self.spawn_card_meta_fetch(url, false, cx);
        }
    }

    fn spawn_card_meta_fetch(&mut self, url: String, overwrite: bool, cx: &mut Context<Self>) {
        let db = self.cards.borrow().db.clone();
        let u = url.clone();
        let task = cx
            .background_executor()
            .spawn(async move { crate::link_card::fetch_metadata(&u, db.as_ref(), overwrite) });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |editor, cx| match result {
                Ok(meta) => {
                    editor.cards.borrow_mut().finish_meta(&url, true);
                    editor.apply_fetched_card_meta(&url, &meta, overwrite, cx);
                }
                Err(_) => {
                    editor.cards.borrow_mut().finish_meta(&url, false);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn apply_fetched_card_meta(
        &mut self,
        url: &str,
        meta: &diana_core::card::PageMetadata,
        overwrite: bool,
        cx: &mut Context<Self>,
    ) {
        let (Some(spans), Some(blocks)) = (self.spans(), self.blocks()) else {
            return;
        };
        let text = self.doc.text();
        let target = spans.iter().find_map(|s| {
            let card = diana_core::card::extract(text, s, &blocks)?;
            (card.data.url == url).then_some(card)
        });
        let Some(card) = target else {
            return;
        };
        if let Some(edit) =
            diana_core::card::apply_metadata_edit(self.doc.text(), &card, meta, overwrite)
        {
            let prev_sel = self.doc.selection();
            let delta =
                edit.replacement.len() as isize - (edit.range.end - edit.range.start) as isize;
            let shift = |p: usize| -> usize {
                if p >= edit.range.end {
                    (p as isize + delta).max(0) as usize
                } else if p > edit.range.start {
                    edit.range.start
                } else {
                    p
                }
            };
            let new_sel = Selection {
                anchor: shift(prev_sel.anchor),
                head: shift(prev_sel.head),
            };
            self.doc.replace(
                edit.range,
                &edit.replacement,
                diana_core::EditKind::Other,
                Instant::now(),
            );
            self.doc.set_selection(new_sel);
            self.changed(cx);
        }
    }
}
