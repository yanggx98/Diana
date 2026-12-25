use super::*;

pub(super) struct FileChange {
    affects_current: bool,
    pub(super) next: Option<PendingTarget>,
}

impl Workspace {
    pub(super) fn changing_current_path(&self) -> bool {
        self.file_change
            .as_ref()
            .is_some_and(|change| change.affects_current)
    }

    // Keep the same session until the disk operation and link rewrites finish.
    // Other notes' autosaves can still run against their unchanged paths.
    fn begin_file_change(&mut self, affects_current: bool, cx: &mut Context<Self>) -> bool {
        if self.file_change.is_some() || self.session.is_loading() {
            self.fail_rename(tr("saving_retry").into(), cx);
            return false;
        }
        if affects_current {
            if !self.save_before_action(cx) {
                self.fail_rename(tr("save_before_action").into(), cx);
                return false;
            }
            self.session.save_timer = None;
        }
        self.file_change = Some(FileChange {
            affects_current,
            next: None,
        });
        true
    }

    fn end_file_change(&mut self, cx: &mut Context<Self>) {
        let Some(change) = self.file_change.take() else {
            return;
        };
        if change.affects_current {
            if self.session.is_modified(cx) {
                self.flush_save(cx);
            } else {
                if self.session.save == SaveState::Dirty {
                    self.session.save = SaveState::Saved;
                }
                self.check_external(cx);
            }
        }
        if let Some(next) = change.next {
            self.navigate_pending(next, cx);
        }
        cx.notify();
    }

    fn finish_relocation(
        &mut self,
        target: Option<Note>,
        renames: &[(PathBuf, PathBuf)],
        (mut files, mut links): (usize, usize),
        cx: &mut Context<Self>,
    ) {
        if let Some(PendingTarget::Note(next)) =
            self.file_change.as_mut().and_then(|c| c.next.as_mut())
            && let Some((_, new)) = renames.iter().find(|(old, _)| old == &next.path)
        {
            next.path = new.clone();
            next.title = new
                .file_stem()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned();
        }
        if let Some(old) = self.session.note().cloned() {
            if let Some(target) = target.clone() {
                self.remember(|config| config.last_note = Some(target.path.clone()));
                self.session.relocate(target, cx);
            }
            if let Some(board) = self.session.board().cloned() {
                let new_path = target.as_ref().map_or(&old.path, |t| &t.path);
                let old_dir = old
                    .path
                    .parent()
                    .or_else(|| self.vault.as_ref().map(Vault::root));
                let new_dir = new_path
                    .parent()
                    .or_else(|| self.vault.as_ref().map(Vault::root));
                if let (Some(old_dir), Some(new_dir)) = (old_dir, new_dir) {
                    let count = board.update(cx, |v, cx| {
                        v.rewrite_note_links(old_dir, new_dir, renames, cx)
                    });
                    if count > 0 {
                        files += 1;
                        links += count;
                    }
                }
                self.refresh_board_note_previews(cx);
            } else {
                let (ef, el) = self.rewrite_open_editor_links(&old.path, renames, cx);
                files += ef;
                links += el;
            }
        } else if let Some(target) = target
            && let Some(change) = &mut self.file_change
        {
            // A previously failed load has no editor to relocate. Retry at its new path.
            change.next.get_or_insert(PendingTarget::Note(target));
        }
        if links > 0 {
            self.status = Some(
                message(
                    "links_updated",
                    &[("links", &links.to_string()), ("files", &files.to_string())],
                )
                .into(),
            );
        }
        self.reload(cx);
    }

    fn finish_trash(&mut self, path: &Path, cx: &mut Context<Self>) {
        if let Some(change) = &mut self.file_change {
            change.next = change.next.take().filter(|target| match target {
                PendingTarget::Note(n) => !n.path.starts_with(path),
                PendingTarget::Folder(p) => !p.starts_with(path),
            });
        }
        if self.changing_current_path() {
            if self.session.is_modified(cx) {
                self.session.save = SaveState::Conflict;
                self.overlays.dialog = Some(ConflictDialog::Removed);
            } else {
                self.close_note(cx);
                return;
            }
        }
        self.reload(cx);
    }

    /// Creates an empty note next to the selected one and opens it.
    #[cfg(test)]
    pub(super) fn new_note(&mut self, cx: &mut Context<Self>) {
        let Some(vault) = self.vault.clone() else {
            return;
        };
        let folder = target_folder(self.session.selected(), vault.root());
        self.create_note_in(folder, cx);
    }

    /// Creates an empty note in `folder` and opens it.
    pub(super) fn create_note_in(&mut self, folder: PathBuf, cx: &mut Context<Self>) {
        let Some(vault) = self.vault.clone() else {
            return;
        };
        self.overlays.folder_menu = None;
        cx.spawn(async move |this, cx| {
            let (v, f) = (vault.clone(), folder.clone());
            let result = cx
                .background_executor()
                .spawn(async move { v.create_note(&f) })
                .await;
            this.update(cx, |this, cx| match result {
                Ok(note) => {
                    // show the new note: open its folder and the folders above it
                    let mut dir = Some(folder.as_path());
                    while let Some(d) = dir.filter(|d| *d != vault.root()) {
                        this.sidebar.expanded.insert(d.to_path_buf());
                        dir = d.parent();
                    }
                    this.sidebar.tab = SidebarTab::Notes;
                    this.reload(cx);
                    this.pending_rename = Some(note.clone());
                    this.select_note(note, cx);
                }
                Err(e) => {
                    this.status = Some(e.to_string().into());
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    // ---- renaming and deleting ---------------------------------------------------------

    pub(super) fn start_rename(&mut self, note: Note, window: &mut Window, cx: &mut Context<Self>) {
        self.sidebar.tab = SidebarTab::Notes;
        self.expand_ancestors(&note.path);
        let name = note.title.clone();
        self.open_name_dialog(RenameTarget::Note(note), name, false, window, cx);
    }

    pub(super) fn start_rename_new_note(
        &mut self,
        note: Note,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.sidebar.tab = SidebarTab::Notes;
        self.expand_ancestors(&note.path);
        let name = note.title.clone();
        self.open_name_dialog(RenameTarget::Note(note), name, true, window, cx);
    }

    pub(super) fn start_rename_folder(
        &mut self,
        folder: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.sidebar.tab = SidebarTab::Notes;
        self.expand_ancestors(&folder);
        let name = folder
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        self.open_name_dialog(RenameTarget::Folder(folder), name, false, window, cx);
    }

    /// Opens an inline name input in the sidebar to create a new folder inside `parent`.
    pub(super) fn start_new_folder(
        &mut self,
        parent: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.sidebar.tab = SidebarTab::Notes;
        self.sidebar.query.clear();
        if self.vault.as_ref().is_some_and(|v| parent != v.root()) {
            self.sidebar.expanded.insert(parent.clone());
            self.expand_ancestors(&parent);
        }
        let scroll_idx = self.tree.as_ref().map(|tree| {
            let rows = visible_rows(tree, &self.sidebar.expanded);
            new_folder_insert_pos(&rows, &parent, self.vault.as_ref().map(Vault::root)).0
        });
        self.open_name_dialog(
            RenameTarget::NewFolder(parent),
            String::new(),
            false,
            window,
            cx,
        );
        if let Some(idx) = scroll_idx {
            self.sidebar
                .tree_scroll
                .scroll_to_item(idx, gpui::ScrollStrategy::Nearest);
        }
    }

    fn open_name_dialog(
        &mut self,
        target: RenameTarget,
        name: String,
        focus_editor_after: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.overlays.menu = None;
        self.overlays.multi_menu = None;
        self.overlays.folder_menu = None;
        let is_new_folder = matches!(target, RenameTarget::NewFolder(_));
        let input = cx.new(|cx| {
            let state = InputState::new(window, cx);
            if is_new_folder {
                state.placeholder(tr("new_folder"))
            } else {
                state
            }
        });
        input.update(cx, |input, cx| {
            input.set_value(name, window, cx);
            input.focus(window, cx);
        });
        let sub = cx.subscribe(&input, |this, _, event: &InputEvent, cx| match event {
            InputEvent::PressEnter { .. } => this.commit_rename(cx),
            InputEvent::Blur => this.on_rename_blur(cx),
            _ => {}
        });
        self.rename = Some(Rename {
            target,
            input,
            error: None,
            focus_editor_after,
            _sub: sub,
        });
        cx.notify();
    }

    /// Clicking outside an inline rename commits a changed name, or cancels if empty/unchanged.
    pub(super) fn on_rename_blur(&mut self, cx: &mut Context<Self>) {
        let Some(rename) = self.rename.as_ref() else {
            return;
        };
        let value = rename.input.read(cx).value().to_string();
        let trimmed = value.trim();
        if trimmed.is_empty() || trimmed == rename.target.original_name() {
            self.rename = None;
            cx.notify();
        } else {
            self.commit_rename(cx);
        }
    }

    pub(super) fn commit_rename(&mut self, cx: &mut Context<Self>) {
        let Some(rename) = self.rename.as_ref() else {
            return;
        };
        let target = rename.target.clone();
        let name = rename.input.read(cx).value().to_string();
        match target {
            RenameTarget::Note(note) => self.perform_rename(note, name, cx),
            RenameTarget::Folder(folder) => self.perform_rename_folder(folder, name, cx),
            RenameTarget::NewFolder(parent) => self.perform_create_folder(parent, name, cx),
        }
    }

    /// Creates the folder `name` inside `parent` and shows it in the tree. A failure is shown in
    /// the dialog.
    fn perform_create_folder(&mut self, parent: PathBuf, name: String, cx: &mut Context<Self>) {
        let Some(vault) = self.vault.clone() else {
            return;
        };
        cx.spawn(async move |this, cx| {
            let (v, p) = (vault.clone(), parent.clone());
            let result = cx
                .background_executor()
                .spawn(async move { v.create_folder(&p, &name) })
                .await;
            this.update(cx, |this, cx| match result {
                Ok(created) => {
                    this.rename = None;
                    // show the new folder: open its parents (it is empty, so not itself)
                    this.expand_ancestors(&created);
                    this.reload(cx);
                    cx.notify();
                }
                Err(e) => this.fail_rename(rename_error(&e), cx),
            })
            .ok();
        })
        .detach();
    }

    /// Renames `folder` to `name`. When the open note is inside it, that note is saved first and
    /// reopened at its new place. A failure is shown in the dialog.
    pub(super) fn perform_rename_folder(
        &mut self,
        folder: PathBuf,
        name: String,
        cx: &mut Context<Self>,
    ) {
        let Some(vault) = self.vault.clone() else {
            return;
        };
        let current = folder
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        if name.trim() == current {
            self.rename = None;
            cx.notify();
            return;
        }
        let open = self
            .session
            .selected()
            .cloned()
            .filter(|n| n.path.starts_with(&folder));
        if !self.begin_file_change(open.is_some(), cx) {
            return;
        }
        let db = self.db.clone();
        let old_notes_in_folder: Vec<PathBuf> = self
            .tree
            .as_ref()
            .map(Folder::all_notes)
            .unwrap_or_default()
            .into_iter()
            .filter(|n| n.path.starts_with(&folder))
            .map(|n| n.path)
            .collect();
        let open_path = self.session.note().map(|n| n.path.clone());
        cx.spawn(async move |this, cx| {
            let target = folder.clone();
            let result = cx
                .background_executor()
                .spawn(async move {
                    let renamed = vault.rename_folder(&target, &name)?;
                    if let (Some(db), Some(old_rel), Some(new_rel)) = (
                        db,
                        VaultDb::rel_key(vault.root(), &target),
                        VaultDb::rel_key(vault.root(), &renamed),
                    ) {
                        let _ = db.rename_folder(&old_rel, &new_rel);
                    }
                    let renames: Vec<(PathBuf, PathBuf)> = old_notes_in_folder
                        .into_iter()
                        .filter_map(|old_p| {
                            let rest = old_p.strip_prefix(&target).ok()?;
                            Some((old_p.clone(), renamed.join(rest)))
                        })
                        .collect();
                    let (files_updated, links_updated) =
                        rewrite_vault_links(&vault, &renames, open_path.as_deref());
                    Ok::<_, VaultError>((renamed, renames, files_updated, links_updated))
                })
                .await;
            this.update(cx, |this, cx| {
                match result {
                    Ok((renamed, renames, files_updated, links_updated)) => {
                        this.rename = None;
                        // everything that remembered a path inside the folder follows it
                        let moved =
                            |p: &Path| p.strip_prefix(&folder).ok().map(|rest| renamed.join(rest));
                        this.sidebar.expanded = this
                            .sidebar
                            .expanded
                            .drain()
                            .map(|p| moved(&p).unwrap_or(p))
                            .collect();
                        this.note_icons = this
                            .note_icons
                            .drain()
                            .map(|(p, icon)| (moved(&p).unwrap_or(p), icon))
                            .collect();
                        if let Some(open_dir) = this.session.folder_path().and_then(moved) {
                            this.session.relocate_folder(open_dir);
                        }
                        if let Some(PendingTarget::Folder(next_dir)) =
                            this.file_change.as_mut().and_then(|c| c.next.as_mut())
                            && let Some(remapped) = moved(next_dir)
                        {
                            *next_dir = remapped;
                        }
                        this.sidebar.search_collapsed.clear();
                        this.finish_relocation(
                            open.and_then(|n| moved(&n.path).map(|path| Note { path, ..n })),
                            &renames,
                            (files_updated, links_updated),
                            cx,
                        );
                    }
                    Err(e) => this.fail_rename(rename_error(&e), cx),
                }
                this.end_file_change(cx);
            })
            .ok();
        })
        .detach();
    }

    /// Moves the confirmed folder to the system trash; the open note, if inside it, is closed.
    pub(super) fn commit_delete_folder(&mut self, cx: &mut Context<Self>) {
        let (Some(vault), Some(folder)) = (self.vault.clone(), self.overlays.delete_folder.take())
        else {
            return;
        };
        let open = self
            .session
            .selected()
            .is_some_and(|n| n.path.starts_with(&folder));
        if !self.begin_file_change(open, cx) {
            return;
        }
        let db = self.db.clone();
        cx.spawn(async move |this, cx| {
            let target = folder.clone();
            let result = cx
                .background_executor()
                .spawn(async move {
                    vault.trash_folder(&target)?;
                    if let (Some(db), Some(rel)) = (db, VaultDb::rel_key(vault.root(), &target)) {
                        let _ = db.remove_folder(&rel);
                    }
                    Ok::<_, VaultError>(())
                })
                .await;
            this.update(cx, |this, cx| {
                match result {
                    Ok(()) => {
                        this.sidebar.expanded.retain(|p| !p.starts_with(&folder));
                        this.note_icons.retain(|p, _| !p.starts_with(&folder));
                        this.sidebar.search_collapsed.clear();
                        this.finish_trash(&folder, cx);
                    }
                    Err(e) => {
                        this.status = Some(message("trash_folder_failed", &[("error", &e)]).into());
                    }
                }
                this.end_file_change(cx);
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    /// Renames `note` to `title`. A failure is shown in the rename dialog when it is open, else in
    /// the status line.
    pub(super) fn perform_rename(&mut self, note: Note, title: String, cx: &mut Context<Self>) {
        let Some(vault) = self.vault.clone() else {
            return;
        };
        if title.trim() == note.title {
            let focus = self.rename.take().is_some_and(|r| r.focus_editor_after);
            if focus {
                self.pending_focus = true;
            }
            cx.notify();
            return;
        }
        let open = self.is_open(&note);
        if !self.begin_file_change(open, cx) {
            return;
        }
        let db = self.db.clone();
        let open_path = self.session.note().map(|n| n.path.clone());
        cx.spawn(async move |this, cx| {
            let target = note.clone();
            let result = cx
                .background_executor()
                .spawn(async move {
                    let renamed = vault.rename_note(&target, &title)?;
                    if let (Some(db), Some(old_rel), Some(new_rel)) = (
                        db,
                        VaultDb::rel_key(vault.root(), &target.path),
                        VaultDb::rel_key(vault.root(), &renamed.path),
                    ) {
                        let _ = db.rename_note(&old_rel, &new_rel);
                    }
                    let renames = vec![(target.path.clone(), renamed.path.clone())];
                    let (files_updated, links_updated) =
                        rewrite_vault_links(&vault, &renames, open_path.as_deref());
                    Ok::<_, VaultError>((renamed, renames, files_updated, links_updated))
                })
                .await;
            this.update(cx, |this, cx| {
                match result {
                    Ok((renamed, renames, files_updated, links_updated)) => {
                        let focus = this.rename.take().is_some_and(|r| r.focus_editor_after);
                        if let Some(icon) = this.note_icons.remove(&note.path) {
                            this.note_icons.insert(renamed.path.clone(), icon);
                        }
                        if open && focus {
                            this.pending_focus = true;
                        }
                        this.finish_relocation(
                            open.then_some(renamed),
                            &renames,
                            (files_updated, links_updated),
                            cx,
                        );
                    }
                    Err(e) => this.fail_rename(rename_error(&e), cx),
                }
                this.end_file_change(cx);
            })
            .ok();
        })
        .detach();
    }

    fn rewrite_open_editor_links(
        &mut self,
        old_path: &Path,
        renames: &[(PathBuf, PathBuf)],
        cx: &mut Context<Self>,
    ) -> (usize, usize) {
        let (Some(vault), Some(editor), Some(note)) = (
            self.vault.as_ref(),
            self.session.editor().cloned(),
            self.session.note(),
        ) else {
            return (0, 0);
        };
        let rewrites = diana_core::link::rewrite_links_in_text(
            vault.root(),
            old_path,
            &note.path,
            editor.read(cx).doc().text(),
            renames,
        );
        if rewrites.is_empty() {
            return (0, 0);
        }
        let count = rewrites.len();
        editor.update(cx, |e, cx| {
            e.apply_link_rewrites(&rewrites, cx);
        });
        (1, count)
    }

    pub(super) fn perform_move_tree_item(
        &mut self,
        item: DraggedTreeItem,
        dest_folder: PathBuf,
        cx: &mut Context<Self>,
    ) {
        if !item.can_move_to(&dest_folder) {
            return;
        }
        match item {
            DraggedTreeItem::Note(note) => self.perform_move_notes(vec![note], dest_folder, cx),
            DraggedTreeItem::Notes(notes) => self.perform_move_notes(notes, dest_folder, cx),
            DraggedTreeItem::Folder { path, .. } => self.perform_move_folder(path, dest_folder, cx),
        }
    }

    fn perform_move_notes(
        &mut self,
        notes: Vec<Note>,
        dest_folder: PathBuf,
        cx: &mut Context<Self>,
    ) {
        let Some(vault) = self.vault.clone() else {
            return;
        };
        let mut seen = HashSet::new();
        let targets: Vec<Note> = notes
            .into_iter()
            .filter(|n| n.path.parent() != Some(dest_folder.as_path()))
            .filter(|n| seen.insert(n.path.clone()))
            .collect();
        if targets.is_empty() {
            return;
        }
        let open_idx = targets.iter().position(|n| self.is_open(n));
        if !self.begin_file_change(open_idx.is_some(), cx) {
            return;
        }
        let db = self.db.clone();
        let open_path = self.session.note().map(|n| n.path.clone());
        let open_path_bg = open_path.clone();
        let dest = dest_folder.clone();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    let mut moved_pairs: Vec<(Note, Note)> = Vec::with_capacity(targets.len());
                    let mut first_error: Option<VaultError> = None;
                    for target in targets {
                        match vault.move_note(&target, &dest) {
                            Ok(moved) => {
                                if let (Some(db), Some(old_rel), Some(new_rel)) = (
                                    db.as_ref(),
                                    VaultDb::rel_key(vault.root(), &target.path),
                                    VaultDb::rel_key(vault.root(), &moved.path),
                                ) {
                                    let _ = db.rename_note(&old_rel, &new_rel);
                                }
                                moved_pairs.push((target, moved));
                            }
                            Err(e) => {
                                first_error.get_or_insert(e);
                            }
                        }
                    }
                    let renames: Vec<(PathBuf, PathBuf)> = moved_pairs
                        .iter()
                        .map(|(old, new)| (old.path.clone(), new.path.clone()))
                        .collect();
                    let (files_updated, links_updated) =
                        rewrite_vault_links(&vault, &renames, open_path_bg.as_deref());
                    (
                        moved_pairs,
                        renames,
                        files_updated,
                        links_updated,
                        first_error,
                    )
                })
                .await;
            this.update(cx, |this, cx| {
                let (moved_pairs, renames, files_updated, links_updated, first_error) = result;
                if !moved_pairs.is_empty() {
                    let open_moved = open_path.as_ref().and_then(|op| {
                        moved_pairs
                            .iter()
                            .find(|(old, _)| &old.path == op)
                            .map(|(_, new)| new.clone())
                    });
                    for (old, new) in &moved_pairs {
                        if let Some(icon) = this.note_icons.remove(&old.path) {
                            this.note_icons.insert(new.path.clone(), icon);
                        }
                        if this.sidebar.selected_notes.remove(&old.path) {
                            this.sidebar.selected_notes.insert(new.path.clone());
                        }
                        if this.sidebar.selection_anchor.as_ref() == Some(&old.path) {
                            this.sidebar.selection_anchor = Some(new.path.clone());
                        }
                    }
                    if this.vault.as_ref().is_some_and(|v| dest_folder != v.root()) {
                        this.sidebar.expanded.insert(dest_folder);
                    }
                    this.finish_relocation(
                        open_moved,
                        &renames,
                        (files_updated, links_updated),
                        cx,
                    );
                }
                if let Some(e) = first_error {
                    this.status = Some(rename_error(&e));
                    cx.notify();
                }
                this.end_file_change(cx);
            })
            .ok();
        })
        .detach();
    }

    fn perform_move_folder(
        &mut self,
        folder: PathBuf,
        dest_parent: PathBuf,
        cx: &mut Context<Self>,
    ) {
        let Some(vault) = self.vault.clone() else {
            return;
        };
        let open = self
            .session
            .selected()
            .cloned()
            .filter(|n| n.path.starts_with(&folder));
        if !self.begin_file_change(open.is_some(), cx) {
            return;
        }
        let db = self.db.clone();
        let old_notes_in_folder: Vec<PathBuf> = self
            .tree
            .as_ref()
            .map(Folder::all_notes)
            .unwrap_or_default()
            .into_iter()
            .filter(|n| n.path.starts_with(&folder))
            .map(|n| n.path)
            .collect();
        let open_path = self.session.note().map(|n| n.path.clone());
        let dest = dest_parent.clone();
        cx.spawn(async move |this, cx| {
            let target = folder.clone();
            let result = cx
                .background_executor()
                .spawn(async move {
                    let moved = vault.move_folder(&target, &dest)?;
                    if let (Some(db), Some(old_rel), Some(new_rel)) = (
                        db,
                        VaultDb::rel_key(vault.root(), &target),
                        VaultDb::rel_key(vault.root(), &moved),
                    ) {
                        let _ = db.rename_folder(&old_rel, &new_rel);
                    }
                    let renames: Vec<(PathBuf, PathBuf)> = old_notes_in_folder
                        .into_iter()
                        .filter_map(|old_p| {
                            let rest = old_p.strip_prefix(&target).ok()?;
                            Some((old_p.clone(), moved.join(rest)))
                        })
                        .collect();
                    let (files_updated, links_updated) =
                        rewrite_vault_links(&vault, &renames, open_path.as_deref());
                    Ok::<_, VaultError>((moved, renames, files_updated, links_updated))
                })
                .await;
            this.update(cx, |this, cx| {
                match result {
                    Ok((moved_dir, renames, files_updated, links_updated)) => {
                        let remap = |p: &Path| {
                            p.strip_prefix(&folder)
                                .ok()
                                .map(|rest| moved_dir.join(rest))
                        };
                        this.sidebar.expanded = this
                            .sidebar
                            .expanded
                            .drain()
                            .map(|p| remap(&p).unwrap_or(p))
                            .collect();
                        this.sidebar.selected_notes = this
                            .sidebar
                            .selected_notes
                            .drain()
                            .map(|p| remap(&p).unwrap_or(p))
                            .collect();
                        if let Some(anchor) = this.sidebar.selection_anchor.take() {
                            this.sidebar.selection_anchor = Some(remap(&anchor).unwrap_or(anchor));
                        }
                        this.sidebar.folder_anims.clear();
                        if this.vault.as_ref().is_some_and(|v| dest_parent != v.root()) {
                            this.sidebar.expanded.insert(dest_parent);
                        }
                        this.note_icons = this
                            .note_icons
                            .drain()
                            .map(|(p, icon)| (remap(&p).unwrap_or(p), icon))
                            .collect();
                        if let Some(open_dir) = this.session.folder_path().and_then(remap) {
                            this.session.relocate_folder(open_dir);
                        }
                        if let Some(PendingTarget::Folder(next_dir)) =
                            this.file_change.as_mut().and_then(|c| c.next.as_mut())
                            && let Some(remapped) = remap(next_dir)
                        {
                            *next_dir = remapped;
                        }
                        this.sidebar.search_collapsed.clear();
                        this.finish_relocation(
                            open.and_then(|n| remap(&n.path).map(|path| Note { path, ..n })),
                            &renames,
                            (files_updated, links_updated),
                            cx,
                        );
                    }
                    Err(e) => {
                        this.status = Some(rename_error(&e));
                        cx.notify();
                    }
                }
                this.end_file_change(cx);
            })
            .ok();
        })
        .detach();
    }

    fn fail_rename(&mut self, error: SharedString, cx: &mut Context<Self>) {
        match &mut self.rename {
            Some(rename) => rename.error = Some(error),
            None => self.status = Some(error),
        }
        cx.notify();
    }

    // ---- searching the vault -----------------------------------------------------------

    pub(super) fn commit_delete(&mut self, cx: &mut Context<Self>) {
        let (Some(vault), Some(note)) = (self.vault.clone(), self.overlays.delete.take()) else {
            return;
        };
        let open = self.is_open(&note);
        if !self.begin_file_change(open, cx) {
            return;
        }
        let db = self.db.clone();
        cx.spawn(async move |this, cx| {
            let target = note.clone();
            let result = cx
                .background_executor()
                .spawn(async move {
                    vault.trash_note(&target)?;
                    if let (Some(db), Some(rel)) =
                        (db, VaultDb::rel_key(vault.root(), &target.path))
                    {
                        let _ = db.remove_note(&rel);
                    }
                    Ok::<_, VaultError>(())
                })
                .await;
            this.update(cx, |this, cx| {
                match result {
                    Ok(()) => {
                        this.note_icons.remove(&note.path);
                        this.sidebar.selected_notes.remove(&note.path);
                        this.finish_trash(&note.path, cx);
                    }
                    Err(e) => {
                        this.status = Some(
                            message("trash_note_failed", &[("name", &note.title), ("error", &e)])
                                .into(),
                        );
                    }
                }
                this.end_file_change(cx);
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    pub(super) fn commit_delete_notes(&mut self, cx: &mut Context<Self>) {
        let (Some(vault), Some(notes)) = (self.vault.clone(), self.overlays.delete_notes.take())
        else {
            return;
        };
        if notes.is_empty() {
            return;
        }
        let affects_current = notes.iter().any(|n| self.is_open(n));
        if !self.begin_file_change(affects_current, cx) {
            return;
        }
        let db = self.db.clone();
        let open_path = self.session.selected().map(|n| n.path.clone());
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    let mut trashed: Vec<PathBuf> = Vec::with_capacity(notes.len());
                    let mut first_error: Option<(String, VaultError)> = None;
                    for target in notes {
                        match vault.trash_note(&target) {
                            Ok(()) => {
                                if let (Some(db), Some(rel)) =
                                    (db.as_ref(), VaultDb::rel_key(vault.root(), &target.path))
                                {
                                    let _ = db.remove_note(&rel);
                                }
                                trashed.push(target.path);
                            }
                            Err(e) => {
                                first_error.get_or_insert((target.title, e));
                            }
                        }
                    }
                    (trashed, first_error)
                })
                .await;
            this.update(cx, |this, cx| {
                let (trashed, first_error) = result;
                let trashed_open = open_path
                    .as_ref()
                    .is_some_and(|op| trashed.iter().any(|p| p == op));
                for path in &trashed {
                    this.note_icons.remove(path);
                    this.sidebar.selected_notes.remove(path);
                    if this.sidebar.selection_anchor.as_ref() == Some(path) {
                        this.sidebar.selection_anchor = None;
                    }
                    if let Some(change) = &mut this.file_change {
                        change.next = change.next.take().filter(|t| !t.path().starts_with(path));
                    }
                }
                if trashed_open {
                    if this.session.is_modified(cx) {
                        this.session.save = SaveState::Conflict;
                        this.overlays.dialog = Some(ConflictDialog::Removed);
                        this.reload(cx);
                    } else {
                        this.close_note(cx);
                    }
                } else if !trashed.is_empty() {
                    this.reload(cx);
                }
                if let Some((name, e)) = first_error {
                    this.status = Some(
                        message("trash_note_failed", &[("name", &name), ("error", &e)]).into(),
                    );
                }
                this.end_file_change(cx);
            })
            .ok();
        })
        .detach();
        cx.notify();
    }
}

/// Scans every note in `vault` (except `skip_path`, which is handled in-memory when open) and
/// atomically rewrites standard Markdown links affected by `renames`. Returns `(files, links)`.
fn rewrite_vault_links(
    vault: &Vault,
    renames: &[(PathBuf, PathBuf)],
    skip_path: Option<&Path>,
) -> (usize, usize) {
    if renames.is_empty() {
        return (0, 0);
    }
    let Ok(notes) = vault.list_notes() else {
        return (0, 0);
    };
    let mut files_updated = 0usize;
    let mut links_updated = 0usize;
    for note in notes {
        let old_path = renames
            .iter()
            .find(|(_, new_p)| *new_p == note.path)
            .map_or(note.path.as_path(), |(old_p, _)| old_p.as_path());
        if skip_path == Some(old_path) {
            continue;
        }
        let Ok(bytes) = std::fs::read(&note.path) else {
            continue;
        };
        let Ok(raw) = std::str::from_utf8(&bytes) else {
            continue;
        };
        let (has_bom, body) = match raw.strip_prefix('\u{FEFF}') {
            Some(stripped) => (true, stripped),
            None => (false, raw),
        };
        let rewrites = diana_core::link::rewrite_links_in_text(
            vault.root(),
            old_path,
            &note.path,
            body,
            renames,
        );
        if rewrites.is_empty() {
            continue;
        }
        let updated = diana_core::link::apply_link_rewrites(body, &rewrites);
        let out_str = if has_bom {
            format!("\u{FEFF}{updated}")
        } else {
            updated
        };
        if vault
            .write_checked(&note, out_str.as_bytes(), diana_core::content_hash(&bytes))
            .is_ok()
        {
            files_updated += 1;
            links_updated += rewrites.len();
        }
    }

    // Also rewrite NoteCard references inside standalone .svg canvas boards across the vault.
    if let Ok(boards) = vault.list_boards() {
        for board in boards {
            let old_path = renames
                .iter()
                .find(|(_, new_p)| *new_p == board.path)
                .map_or(board.path.as_path(), |(old_p, _)| old_p.as_path());
            if skip_path == Some(old_path) {
                continue;
            }
            let Ok(bytes) = std::fs::read(&board.path) else {
                continue;
            };
            let Ok(raw) = std::str::from_utf8(&bytes) else {
                continue;
            };
            let Ok(mut doc) = diana_core::canvas::from_svg(raw) else {
                continue;
            };
            let old_dir = old_path.parent().unwrap_or_else(|| vault.root());
            let new_dir = board.path.parent().unwrap_or_else(|| vault.root());
            let count = diana_core::canvas::rewrite_board_note_links(
                &mut doc,
                vault.root(),
                old_dir,
                new_dir,
                renames,
            );
            if count == 0 {
                continue;
            }
            let dark = doc.background == diana_core::canvas::CanvasBackground::Dark;
            if let Ok(svg) = diana_core::canvas::to_svg(&doc, dark)
                && vault
                    .write_checked(&board, svg.as_bytes(), diana_core::content_hash(&bytes))
                    .is_ok()
            {
                files_updated += 1;
                links_updated += count;
            }
        }
    }

    (files_updated, links_updated)
}
