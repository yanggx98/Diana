use super::*;

impl Workspace {
    pub(super) fn schedule_save(&mut self, cx: &mut Context<Self>) {
        self.session.save_timer = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(AUTOSAVE_DELAY).await;
            this.update(cx, |this, cx| this.save_now(cx)).ok();
        }));
    }

    /// Saves now instead of waiting for the autosave delay.
    pub(super) fn flush_save(&mut self, cx: &mut Context<Self>) {
        self.session.save_timer = None;
        self.save_now(cx);
    }

    pub(super) fn resume_git(&mut self, cx: &mut Context<Self>) {
        if let Some(panel) = &self.git_panel
            && self.session.save != SaveState::Saving
        {
            let ok = self.session.save == SaveState::Saved
                && self
                    .session
                    .editor()
                    .is_none_or(|e| !e.read(cx).doc().is_modified());
            panel.view.update(cx, |panel, cx| panel.saved(ok, cx));
        }
    }

    fn save_now(&mut self, cx: &mut Context<Self>) {
        self.session.save_timer = None;
        let (Some((note, editor)), Some(vault)) = (self.session.snapshot(), self.vault.clone())
        else {
            return;
        };
        if matches!(self.session.save, SaveState::Saving | SaveState::Conflict) {
            return;
        }
        let (text, bytes, hash) = {
            let doc = editor.read(cx).doc();
            if !doc.is_modified() {
                self.session.save = SaveState::Saved;
                cx.notify();
                return;
            }
            (doc.text().to_owned(), doc.to_bytes(), doc.disk_hash())
        };
        self.session.save = SaveState::Saving;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let (written, target) = (bytes.clone(), note.clone());
            let result = cx
                .background_executor()
                .spawn(async move { vault.write_checked(&target, &written, hash) })
                .await;
            this.update(cx, |this, cx| {
                this.finish_save(editor, note, text, bytes, result, cx)
            })
            .ok();
        })
        .detach();
    }

    fn finish_save(
        &mut self,
        editor: Entity<Editor>,
        note: Note,
        text: String,
        bytes: Vec<u8>,
        result: Result<u64, VaultError>,
        cx: &mut Context<Self>,
    ) {
        if self.session.editor() != Some(&editor) {
            return;
        }
        match result {
            Ok(hash) => {
                self.refresh_tags_of(vec![note.path.clone()], cx);
                editor.update(cx, |e, _| e.doc_mut().mark_saved(text, &bytes, hash));
                self.session.close_warned = false;
                self.pet.update(cx, |p, cx| p.on_celebrate(cx));
                let modified = editor.read(cx).doc().is_modified();
                self.session.save = SaveState::after_write(modified);
                if modified {
                    self.schedule_save(cx);
                }
                if let Some(next) = self.session.pending_select.take() {
                    self.select_note(next, cx);
                }
            }
            Err(VaultError::Conflict(_)) => {
                self.session.pending_select = None;
                self.session.save = SaveState::Conflict;
                self.overlays.dialog = Some(ConflictDialog::Changed);
            }
            Err(e) => {
                self.session.pending_select = None;
                let message = message("save_note_failed", &[("name", &note.title), ("error", &e)]);
                self.session.save = SaveState::Failed(message.clone());
                self.status = Some(message.into());
            }
        }
        self.resume_git(cx);
        cx.notify();
    }

    /// Called when the window is asked to close. Saves first (a single small write on the UI
    /// thread is acceptable while quitting). When that fails the first close is refused with a
    /// message; closing again discards the edits.
    pub(super) fn can_close(&mut self, cx: &mut Context<Self>) -> bool {
        let (Some((note, editor)), Some(vault)) = (self.session.snapshot(), self.vault.clone())
        else {
            return true;
        };
        if self.session.save == SaveState::Saving {
            // the autosave in flight changes the file under our feet; a second write now would
            // look like an outside change. It finishes in moments: close again then.
            self.status = Some(tr("saving_close").into());
            cx.notify();
            return false;
        }
        let (bytes, hash) = {
            let doc = editor.read(cx).doc();
            if !doc.is_modified() {
                return true;
            }
            (doc.to_bytes(), doc.disk_hash())
        };
        if self.session.close_warned {
            return true;
        }
        match vault.write_checked(&note, &bytes, hash) {
            Ok(_) => true,
            Err(e) => {
                self.session.close_warned = true;
                self.session.save = match e {
                    VaultError::Conflict(_) => {
                        self.overlays.dialog = Some(ConflictDialog::Changed);
                        SaveState::Conflict
                    }
                    _ => SaveState::Failed(e.to_string()),
                };
                self.status = Some(message("close_unsaved", &[("name", &note.title)]).into());
                cx.notify();
                false
            }
        }
    }

    // ---- changes made outside Diana ----------------------------------------------------
}
