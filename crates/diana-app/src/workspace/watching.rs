use super::*;

impl Workspace {
    /// Compares the file on disk with what the editor was loaded from.
    /// Starts reacting to changes made outside the app (from now on, and for every vault opened
    /// later). Tests leave it off: there is no point in a real file watcher there.
    pub fn enable_watching(&mut self, cx: &mut Context<Self>) {
        self.watching = true;
        self.start_watching(cx);
    }

    /// Watches the vault's folder (replacing a watch on the previous one).
    pub(super) fn start_watching(&mut self, cx: &mut Context<Self>) {
        self.watch_task = None;
        self.watcher = None;
        let Some(vault) = &self.vault else {
            return;
        };
        match VaultWatcher::start(vault.root()) {
            Ok(watcher) => self.watcher = Some(watcher),
            Err(e) => {
                self.status = Some(message("watch_failed", &[("error", &e)]).into());
                return;
            }
        }
        self.watch_task = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(WATCH_TICK).await;
                let alive = this.update(cx, |this, cx| {
                    if let Some(changes) = this.watcher.as_ref().and_then(VaultWatcher::take) {
                        this.apply_changes(changes, cx);
                    }
                });
                if alive.is_err() {
                    break;
                }
            }
        }));
    }

    // ---- tags --------------------------------------------------------------------------

    /// Reacts to changes made outside the app: the open note is checked against the disk (the
    /// same rules as when the window gets the focus back: reloaded when it has no unsaved edits,
    /// the conflict dialog otherwise) and the tree is scanned again when a note or folder came,
    /// went or moved.
    pub(super) fn apply_changes(&mut self, changes: Changes, cx: &mut Context<Self>) {
        if self
            .session
            .note()
            .is_some_and(|n| changes.touches(&n.path))
        {
            self.check_external(cx);
        }
        if self
            .vault
            .as_ref()
            .is_some_and(|vault| changes.touches(&vault.root().join(".diana/icons.toml")))
            || self
                .tree
                .as_ref()
                .is_some_and(|tree| changes.tree_is_stale(tree))
        {
            self.reload(cx);
        }
        // notes edited elsewhere may have other tags now (a removed one is forgotten)
        let edited: Vec<PathBuf> = changes
            .changed
            .iter()
            .filter(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("md")))
            .cloned()
            .collect();
        if !edited.is_empty() && self.session.board().is_some() {
            self.refresh_board_note_previews(cx);
        }
        if !edited.is_empty() && self.session.is_folder() {
            self.refresh_open_folder(cx);
        }
        self.refresh_tags_of(edited, cx);
    }

    pub(super) fn check_external(&mut self, cx: &mut Context<Self>) {
        if self.changing_current_path() || self.session.save == SaveState::Saving {
            return;
        }
        let Some(vault) = self.vault.clone() else {
            return;
        };
        if let Some((note, board, disk_hash)) = self.session.board_snapshot() {
            let path = note.path.clone();
            cx.spawn(async move |this, cx| {
                let result = cx
                    .background_executor()
                    .spawn(async move { vault.current_hash(&note) })
                    .await;
                this.update(cx, |this, cx| {
                    if this.session.note().is_some_and(|n| n.path == path)
                        && this.session.board() == Some(&board)
                    {
                        this.apply_external_board(board, disk_hash, result, cx);
                    }
                })
                .ok();
            })
            .detach();
            return;
        }
        let Some((note, editor)) = self.session.snapshot() else {
            return;
        };
        let path = note.path.clone();
        let hash = editor.read(cx).doc().disk_hash();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { vault.current_hash(&note) })
                .await;
            this.update(cx, |this, cx| {
                if this.session.note().is_some_and(|n| n.path == path)
                    && editor.read(cx).doc().disk_hash() == hash
                {
                    this.apply_external(editor, result, cx);
                }
            })
            .ok();
        })
        .detach();
    }

    fn apply_external(
        &mut self,
        editor: Entity<Editor>,
        result: Result<u64, VaultError>,
        cx: &mut Context<Self>,
    ) {
        if self.changing_current_path()
            || self.session.editor() != Some(&editor)
            || self.session.save == SaveState::Saving
        {
            return;
        }
        let doc = editor.read(cx).doc();
        let missing = matches!(
            &result,
            Err(VaultError::Io { source, .. }) if source.kind() == std::io::ErrorKind::NotFound
        );
        let changed = matches!(&result, Ok(h) if *h != doc.disk_hash());
        match external_action(doc.is_modified(), changed, missing) {
            ExternalAction::Nothing => {}
            ExternalAction::Reload => self.reload_from_disk(cx),
            ExternalAction::Conflict => {
                self.session.save = SaveState::Conflict;
                self.session.save_timer = None;
                self.overlays.dialog = Some(ConflictDialog::Changed);
            }
            ExternalAction::Missing => {
                self.session.save = SaveState::Conflict;
                self.session.save_timer = None;
                self.overlays.dialog = Some(ConflictDialog::Removed);
            }
        }
        cx.notify();
    }

    fn apply_external_board(
        &mut self,
        board: Entity<crate::canvas::CanvasView>,
        disk_hash: u64,
        result: Result<u64, VaultError>,
        cx: &mut Context<Self>,
    ) {
        if self.changing_current_path()
            || self.session.board() != Some(&board)
            || self.session.save == SaveState::Saving
        {
            return;
        }
        let missing = matches!(
            &result,
            Err(VaultError::Io { source, .. }) if source.kind() == std::io::ErrorKind::NotFound
        );
        let changed = matches!(&result, Ok(h) if *h != disk_hash);
        match external_action(board.read(cx).is_dirty(), changed, missing) {
            ExternalAction::Nothing => {}
            ExternalAction::Reload => self.reload_from_disk(cx),
            ExternalAction::Conflict => {
                self.session.save = SaveState::Conflict;
                self.session.save_timer = None;
                self.overlays.dialog = Some(ConflictDialog::Changed);
            }
            ExternalAction::Missing => {
                self.session.save = SaveState::Conflict;
                self.session.save_timer = None;
                self.overlays.dialog = Some(ConflictDialog::Removed);
            }
        }
        cx.notify();
    }

    /// Replaces the editor's (or standalone board's) contents with what is on disk, discarding unsaved edits.
    pub(super) fn reload_from_disk(&mut self, cx: &mut Context<Self>) {
        self.overlays.dismiss_handle_menus();
        self.overlays.dialog = None;
        let Some(vault) = self.vault.clone() else {
            return;
        };
        if let Some((note, board, disk_hash)) = self.session.board_snapshot() {
            cx.spawn(async move |this, cx| {
                let target = note.clone();
                let result = cx
                    .background_executor()
                    .spawn(async move {
                        let bytes = vault.read_bytes(&target).map_err(|e| e.to_string())?;
                        let hash = diana_core::content_hash(&bytes);
                        let text = std::str::from_utf8(&bytes)
                            .map_err(|e| format!("{}: {e}", target.title))?;
                        let doc = diana_core::canvas::from_svg(text)
                            .map_err(|e| format!("{}: {e}", target.title))?;
                        Ok::<_, String>((doc, hash))
                    })
                    .await;
                this.update(cx, |this, cx| {
                    if this.changing_current_path()
                        || this.session.save == SaveState::Saving
                        || this.session.board() != Some(&board)
                        || this.session.loaded_board().map(|(_, _, h)| h) != Some(disk_hash)
                    {
                        return;
                    }
                    match result {
                        Ok((doc, new_hash)) => {
                            this.session.set_board_disk_hash(&board, new_hash);
                            board.update(cx, |v, cx| v.replace_doc_from_disk(doc, cx));
                            this.session.save = SaveState::Saved;
                            this.session.save_timer = None;
                            this.refresh_board_note_previews(cx);
                        }
                        Err(message) => this.status = Some(message.into()),
                    }
                    cx.notify();
                })
                .ok();
            })
            .detach();
            return;
        }
        let Some((note, editor)) = self.session.snapshot() else {
            return;
        };
        let version = editor.read(cx).version();
        let hash = editor.read(cx).doc().disk_hash();
        cx.spawn(async move |this, cx| {
            let target = note.clone();
            let result = cx
                .background_executor()
                .spawn(async move {
                    vault.read_bytes(&target).map(|bytes| {
                        let op =
                            diana_core::git::conflict_operation(vault.root(), &target.path, &bytes);
                        (bytes, op)
                    })
                })
                .await;
            this.update(cx, |this, cx| {
                if this.changing_current_path()
                    || this.session.save == SaveState::Saving
                    || this.session.editor() != Some(&editor)
                    || editor.read(cx).version() != version
                    || editor.read(cx).doc().disk_hash() != hash
                {
                    return;
                }
                match result.map_err(|e| e.to_string()).and_then(|(bytes, op)| {
                    Document::from_bytes(&bytes)
                        .map(|doc| (doc, op))
                        .map_err(|e| format!("{}: {e}", note.title))
                }) {
                    Ok((doc, op)) => {
                        editor.update(cx, |e, cx| {
                            e.set_document(doc, cx);
                            e.set_conflict_operation(op, cx);
                        });
                        this.session.save = SaveState::Saved;
                        this.session.save_timer = None;
                    }
                    Err(message) => this.status = Some(message.into()),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }
}
