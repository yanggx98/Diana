use super::*;

impl Workspace {
    /// Turns on remembering the open folder and note in the config file, and reopens `note` once
    /// the vault has been scanned. Also restores minimal mode if it was enabled last run.
    pub fn remember_in_config(&mut self, note: Option<PathBuf>) {
        self.config_path = config::default_path();
        self.restore = note;
        if let Some(path) = &self.config_path {
            let cfg = Config::load_from(path);
            if cfg.minimal_mode.unwrap_or(false) {
                self.animation.minimal.snap(true);
            }
            if let Some(layout) = cfg
                .folder_view_layout
                .as_deref()
                .and_then(diana_core::folder_view::FolderLayout::from_id)
            {
                self.folder_layout = layout;
            }
            if let Some(sort) = cfg
                .folder_view_sort
                .as_deref()
                .and_then(diana_core::folder_view::FolderSort::from_id)
            {
                self.folder_sort = sort;
            }
        }
    }

    /// Changes the remembered settings, if remembering is on.
    pub(super) fn remember(&mut self, change: impl FnOnce(&mut Config)) {
        let Some(path) = &self.config_path else {
            return;
        };
        let mut config = Config::load_from(path);
        change(&mut config);
        if let Err(e) = config.save_to(path) {
            self.status = Some(message("save_settings_failed", &[("error", &e)]).into());
        }
    }

    /// Opens the note (and optional `#heading` anchor) that a clicked link points to, or jumps to
    /// an in-note `#heading` anchor. Missing targets are reported in the status line.
    pub(super) fn open_note_link(&mut self, cx: &mut Context<Self>) {
        let (Some((note, editor)), Some(vault)) = (self.session.snapshot(), self.vault.clone())
        else {
            return;
        };
        let Some(address) = editor.update(cx, |e, _| e.take_note_link()) else {
            return;
        };
        let target = note.path.parent().and_then(|dir| {
            diana_core::link::resolve_note_link_target(vault.root(), dir, &address)
        });
        match target {
            Some(diana_core::link::NoteLinkTarget {
                path: None,
                anchor: Some(anchor),
            }) => {
                let line = diana_core::link::find_heading_line(editor.read(cx).doc.text(), &anchor);
                if let Some(line) = line {
                    self.scroll_velocity = 0.0;
                    editor.update(cx, |e, cx| e.go_to_line(line, cx));
                    cx.notify();
                } else {
                    self.status = Some(message("link_missing", &[("address", &address)]).into());
                    cx.notify();
                }
            }
            Some(diana_core::link::NoteLinkTarget {
                path: Some(path),
                anchor,
            }) if self
                .tree
                .as_ref()
                .is_some_and(|t| t.find_note(&path).is_some()) =>
            {
                if path == note.path {
                    if let Some(anchor) = anchor {
                        if let Some(line) =
                            diana_core::link::find_heading_line(editor.read(cx).doc.text(), &anchor)
                        {
                            self.scroll_velocity = 0.0;
                            editor.update(cx, |e, cx| e.go_to_line(line, cx));
                            cx.notify();
                        } else {
                            self.status =
                                Some(message("link_missing", &[("address", &address)]).into());
                            cx.notify();
                        }
                    }
                    return;
                }
                self.pending_anchor = anchor.map(|a| (path.clone(), a));
                self.restore_note(&path, cx);
            }
            _ => {
                if let Some(path) = note
                    .path
                    .parent()
                    .and_then(|dir| {
                        diana_core::link::resolve_local_file(vault.root(), dir, &address)
                    })
                    .filter(|p| p.is_file())
                {
                    if let Err(err) = open_local_file(&path) {
                        self.status = Some(err.into());
                        cx.notify();
                    }
                    return;
                }
                self.status = Some(message("link_missing", &[("address", &address)]).into());
                cx.notify();
            }
        }
    }

    /// Opens the note or standalone board at `path` (and unfolds the folders above it) if the tree has it.
    pub(super) fn restore_note(&mut self, path: &Path, cx: &mut Context<Self>) {
        let Some(note) = self
            .tree
            .as_ref()
            .and_then(|tree| tree.find_entry(path))
            .cloned()
        else {
            return;
        };
        self.expand_ancestors(path);
        self.select_note(note, cx);
    }

    /// Scans the vault on a background thread and shows the result when it is ready.
    pub(super) fn reload(&mut self, cx: &mut Context<Self>) {
        let Some(vault) = self.vault.clone() else {
            return;
        };
        let root = vault.root().to_path_buf();
        let existing_db = self.db.clone();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    let tree = vault.tree().map_err(|e| e.to_string())?;
                    let db = match existing_db {
                        Some(db) => db,
                        None => VaultDb::open(vault.root()).map_err(|e| e.to_string())?,
                    };
                    let icons = db.load_icons().map(|icons| {
                        icons
                            .into_iter()
                            .map(|(rel, icon)| (vault.root().join(rel), icon))
                            .collect()
                    });
                    Ok::<_, String>((tree, db, icons))
                })
                .await;
            this.update(cx, |this, cx| {
                if this.vault.as_ref().map(Vault::root) != Some(root.as_path()) {
                    return;
                }
                match result {
                    Ok((tree, db, icons)) => {
                        this.sidebar.prune_selected_notes(&tree);
                        this.tree = Some(tree);
                        this.db = Some(db);
                        match icons {
                            Ok(icons) => {
                                this.note_icons = icons;
                                this.status = None;
                            }
                            Err(error) => this.status = Some(error.to_string().into()),
                        }
                        this.refresh_backlinks(cx);
                        this.refresh_tag_index(cx);
                        this.refresh_board_available_notes(cx);
                        this.refresh_board_note_previews(cx);
                        this.refresh_open_folder(cx);
                        if let Some(path) = this.restore.take() {
                            this.restore_note(&path, cx);
                        }
                    }
                    Err(e) => this.status = Some(e.into()),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    pub(super) fn select_note(&mut self, note: Note, cx: &mut Context<Self>) {
        self.sidebar.selected_notes.clear();
        self.sidebar.selection_anchor = Some(note.path.clone());
        if let Some(change) = &mut self.file_change {
            change.next = Some(PendingTarget::Note(note));
            return;
        }
        if self.session.note() == Some(&note) {
            self.session.pending_select = None;
            return;
        }
        if self.session.save == SaveState::Saving {
            self.session.pending_select = Some(PendingTarget::Note(note));
            return;
        }
        if self.session.is_modified(cx) {
            if self.session.save.blocks_switching() {
                self.status = Some(tr("unsaved_switch").into());
                cx.notify();
                return;
            }
            // save first; the switch happens when the write has finished
            self.session.pending_select = Some(PendingTarget::Note(note));
            self.flush_save(cx);
            return;
        }
        let Some(vault) = self.vault.clone() else {
            return;
        };
        self.session = NoteSession::load(note, vault, cx);
        self.scroll_velocity = 0.0;
        self.indexes.clear_backlinks();
        self.overlays.dialog = None;
        self.overlays.canvas = None;
        self.overlays.pending_drawing = false;
        self.overlays.pending_edit_drawing = None;
        self.animation.reset_indicator();
        cx.notify();
    }

    pub(super) fn expand_ancestors(&mut self, path: &Path) {
        let Some(vault) = self.vault.as_ref() else {
            return;
        };
        let mut dir = path.parent();
        while let Some(d) = dir.filter(|d| *d != vault.root()) {
            self.sidebar.expanded.insert(d.to_path_buf());
            dir = d.parent();
        }
    }

    /// Opens `note` and selects `range` in it.
    pub(super) fn jump_to(&mut self, note: Note, range: Range<usize>, cx: &mut Context<Self>) {
        // folders above the note are opened so it shows in the sidebar
        self.expand_ancestors(&note.path);
        if self.session.note().is_some_and(|n| n.path == note.path)
            && let Some(editor) = self.session.editor().cloned()
        {
            editor.update(cx, |e, cx| e.select_range(range, cx));
            self.pending_focus = true;
            return;
        }
        self.pending_jump = Some((note.path.clone(), range));
        self.pending_focus = true;
        self.select_note(note, cx);
    }

    pub(super) fn jump_to_backlink(
        &mut self,
        source: Note,
        entry: diana_core::link::Backlink,
        cx: &mut Context<Self>,
    ) {
        let (Some(vault), Some(target), Some(editor)) = (
            &self.vault,
            self.session.note(),
            self.session.editor().cloned(),
        ) else {
            return;
        };
        let root = vault.root().to_path_buf();
        let target = target.path.clone();
        let old_range = entry.range.clone();
        cx.spawn(async move |this, cx| {
            let range = cx
                .background_executor()
                .spawn(async move { entry.current_range(&root, &target) })
                .await;
            this.update(cx, |this, cx| {
                if this.session.editor() != Some(&editor) {
                    return;
                }
                if range.as_ref() != Some(&old_range) {
                    this.refresh_tags_of(vec![source.path.clone()], cx);
                }
                if let Some(range) = range {
                    this.jump_to(source, range, cx);
                } else {
                    this.select_note(source, cx);
                }
            })
            .ok();
        })
        .detach();
    }

    pub(super) fn open_relative_note(&mut self, rel: &Path, cx: &mut Context<Self>) {
        let Some(vault) = &self.vault else {
            return;
        };
        let full = vault.root().join(rel);
        if let Ok(notes) = vault.list_notes()
            && let Some(note) = notes.into_iter().find(|n| n.path == full)
        {
            self.select_note(note, cx);
        }
    }

    // ---- emoji -------------------------------------------------------------------------

    /// Closes the open note (its file was removed).
    /// Asks for a folder and opens it as the vault; the folder is remembered for the next start.
    pub(super) fn choose_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let chosen = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some(tr("open").into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(paths))) = chosen.await else {
                return;
            };
            let Some(root) = paths.into_iter().next() else {
                return;
            };
            this.update_in(cx, |this, window, cx| {
                if this.switch_vault(root.clone(), cx) {
                    this.sidebar.search.update(cx, |search, cx| {
                        search.set_value("", window, cx);
                    });
                    this.remember(|c| {
                        c.last_vault = Some(root);
                        c.last_note = None;
                    });
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Opens `root` as the vault in place of the current one. The open note is saved first; when
    /// that fails nothing changes. Returns whether the vault was switched.
    pub(super) fn switch_vault(&mut self, root: PathBuf, cx: &mut Context<Self>) -> bool {
        if !self.save_before_action(cx) {
            return false;
        }
        match Vault::open(&root) {
            Ok(vault) => {
                self.overlays.menu = None;
                self.overlays.multi_menu = None;
                self.overlays.emoji_picker = None;
                self.overlays.search_panel = None;
                self.overlays.canvas = None;
                self.overlays.pending_drawing = false;
                self.overlays.pending_edit_drawing = None;
                self.git_panel = None;
                self.git_open = false;
                self.git_toggled = false;
                self.pending_jump = None;
                self.pending_anchor = None;
                self.rename = None;
                self.overlays.delete = None;
                self.overlays.delete_notes = None;
                self.overlays.folder_menu = None;
                self.overlays.delete_folder = None;
                self.vault = Some(vault);
                if self.watching {
                    self.start_watching(cx);
                }
                self.db = None;
                self.note_icons.clear();
                self.indexes = IndexState::default();
                self.sidebar.reset_for_vault();
                self.tree = None;
                self.close_note(cx);
                true
            }
            Err(e) => {
                self.status = Some(
                    message(
                        "open_vault_failed",
                        &[("path", &root.display()), ("error", &e)],
                    )
                    .into(),
                );
                cx.notify();
                false
            }
        }
    }

    pub(super) fn close_note(&mut self, cx: &mut Context<Self>) {
        self.overlays.dismiss_handle_menus();
        self.prop_edit = None;
        self.overlays.lightbox = None;
        self.overlays.canvas = None;
        self.overlays.pending_drawing = false;
        self.overlays.pending_edit_drawing = None;
        self.animation.reset_indicator();
        self.overlays.dialog = None;
        self.find_bar = None;
        self.session = NoteSession::default();
        self.scroll_velocity = 0.0;
        self.indexes.clear_backlinks();
        self.remember(|c| c.last_note = None);
        self.reload(cx);
        cx.notify();
    }
}

/// Opens a local attachment file with the operating system's default application.
fn open_local_file(path: &Path) -> Result<(), String> {
    #[cfg(target_os = "windows")]
    let status = std::process::Command::new("cmd")
        .args(["/C", "start", ""])
        .arg(path)
        .spawn();
    #[cfg(target_os = "macos")]
    let status = std::process::Command::new("open").arg(path).spawn();
    #[cfg(all(unix, not(target_os = "macos")))]
    let status = std::process::Command::new("xdg-open").arg(path).spawn();
    status.map(|_| ()).map_err(|e| e.to_string())
}
