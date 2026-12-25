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
            let ok = self.file_change.is_none()
                && self.session.save == SaveState::Saved
                && !self.session.is_modified(cx);
            panel.view.update(cx, |panel, cx| panel.saved(ok, cx));
        }
    }

    fn save_now(&mut self, cx: &mut Context<Self>) {
        self.session.save_timer = None;
        if self.changing_current_path() {
            return;
        }
        if matches!(self.session.save, SaveState::Saving | SaveState::Conflict) {
            return;
        }
        let Some(vault) = self.vault.clone() else {
            return;
        };

        if let Some((note, board, disk_hash)) = self.session.board_snapshot() {
            if !board.read(cx).is_dirty() {
                self.session.save = SaveState::Saved;
                cx.notify();
                return;
            }
            let bytes = match board.update(cx, |view, cx| view.export_svg_bytes(cx)) {
                Ok(b) => b,
                Err(err) => {
                    let message = message(
                        "save_note_failed",
                        &[("name", &note.title), ("error", &err)],
                    );
                    self.session.save = SaveState::Failed(message.clone());
                    self.status = Some(message.into());
                    cx.notify();
                    return;
                }
            };
            self.session.save = SaveState::Saving;
            cx.notify();
            cx.spawn(async move |this, cx| {
                let target = note.clone();
                let result = cx
                    .background_executor()
                    .spawn(async move { vault.write_checked(&target, &bytes, disk_hash) })
                    .await;
                this.update(cx, |this, cx| {
                    this.finish_board_save(board, note, result, cx)
                })
                .ok();
            })
            .detach();
            return;
        }

        let Some((note, editor)) = self.session.snapshot() else {
            return;
        };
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
                    self.navigate_pending(next, cx);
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

    fn finish_board_save(
        &mut self,
        board: Entity<crate::canvas::CanvasView>,
        note: Note,
        result: Result<u64, VaultError>,
        cx: &mut Context<Self>,
    ) {
        if self.session.board() != Some(&board) {
            return;
        }
        match result {
            Ok(hash) => {
                self.session.set_board_disk_hash(&board, hash);
                board.update(cx, |v, cx| v.mark_saved_external(cx));
                self.session.close_warned = false;
                let modified = board.read(cx).is_dirty();
                self.session.save = SaveState::after_write(modified);
                if modified {
                    self.schedule_save(cx);
                }
                if let Some(next) = self.session.pending_select.take() {
                    self.navigate_pending(next, cx);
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

    pub(super) fn can_close(&mut self, cx: &mut Context<Self>) -> bool {
        if self.file_change.is_some() || self.session.save == SaveState::Saving {
            self.status = Some(tr("saving_close").into());
            cx.notify();
            return false;
        }
        if self.session.close_warned || self.save_before_action(cx) {
            return true;
        }
        if let Some(note) = self.session.note() {
            self.status = Some(message("close_unsaved", &[("name", &note.title)]).into());
            self.session.close_warned = true;
            cx.notify();
        }
        false
    }

    /// Only a second window-close request may discard edits. A failed action
    /// leaves the session alive, so even a synchronous write must update its hash.
    pub(super) fn save_before_action(&mut self, cx: &mut Context<Self>) -> bool {
        if self.file_change.is_some() || self.session.save == SaveState::Saving {
            self.status = Some(tr("saving_retry").into());
            cx.notify();
            return false;
        }
        let Some(vault) = self.vault.clone() else {
            return true;
        };
        if let Some((note, board, disk_hash)) = self.session.board_snapshot() {
            if !board.read(cx).is_dirty() {
                return true;
            }
            if self.session.save == SaveState::Conflict {
                self.status = Some(tr("save_before_action").into());
                cx.notify();
                return false;
            }
            let bytes = match board.update(cx, |v, cx| v.export_svg_bytes(cx)) {
                Ok(b) => b,
                Err(e) => {
                    let msg = message("save_note_failed", &[("name", &note.title), ("error", &e)]);
                    self.session.save = SaveState::Failed(msg.clone());
                    self.status = Some(msg.into());
                    cx.notify();
                    return false;
                }
            };
            let result = vault.write_checked(&note, &bytes, disk_hash);
            let saved = result.is_ok();
            self.session.save_timer = None;
            self.finish_board_save(board, note, result, cx);
            return saved;
        }
        let Some((note, editor)) = self.session.snapshot() else {
            return true;
        };
        let doc = editor.read(cx).doc();
        if !doc.is_modified() {
            return true;
        }
        if self.session.save == SaveState::Conflict {
            self.status = Some(tr("save_before_action").into());
            cx.notify();
            return false;
        }
        let text = doc.text().to_owned();
        let bytes = doc.to_bytes();
        let result = vault.write_checked(&note, &bytes, doc.disk_hash());
        let saved = result.is_ok();
        self.session.save_timer = None;
        self.finish_save(editor, note, text, bytes, result, cx);
        saved
    }
}
