use super::*;

impl Workspace {
    /// Turns on remembering the open folder and note in the config file, and reopens `note` once
    /// the vault has been scanned. Also restores minimal mode if it was enabled last run.
    pub fn remember_in_config(&mut self, note: Option<PathBuf>) {
        self.config_path = config::default_path();
        self.restore = note;
        if let Some(path) = &self.config_path
            && Config::load_from(path).minimal_mode.unwrap_or(false)
        {
            self.minimal.snap(true);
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
        let (Some(editor), Some(note), Some(vault)) = (
            self.editor.clone(),
            self.editor_note.clone(),
            self.vault.clone(),
        ) else {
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

    /// Opens the note at `path` (and unfolds the folders above it) if the tree has it.
    pub(super) fn restore_note(&mut self, path: &Path, cx: &mut Context<Self>) {
        let Some(note) = self
            .tree
            .as_ref()
            .and_then(|tree| tree.find_note(path))
            .cloned()
        else {
            return;
        };
        for dir in path.ancestors().skip(1) {
            self.expanded.insert(dir.to_path_buf());
        }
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
                        if this.tree.is_none() {
                            this.expanded = top_level_folders(&tree);
                        }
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
        if self.selected.as_ref() == Some(&note) && self.editor.is_some() {
            return;
        }
        if let Some(editor) = &self.editor
            && editor.read(cx).doc().is_modified()
        {
            if self.save.blocks_switching() {
                self.status = Some(tr("unsaved_switch").into());
                cx.notify();
                return;
            }
            // save first; the switch happens when the write has finished
            self.pending_select = Some(note);
            self.flush_save(cx);
            return;
        }
        self.pending_select = None;
        self.selected = Some(note.clone());
        self.editor = None;
        self.editor_note = None;
        self.backlinks.clear();
        self.backlink_query = None;
        self.editor_sub = None;
        self.save = SaveState::Saved;
        self.save_timer = None;
        self.dialog = None;
        self.close_warned = false;
        self.outline_indicator_y = None;
        cx.notify();
        let Some(vault) = self.vault.clone() else {
            return;
        };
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
                // The user may have clicked another note while this one was loading.
                if this.selected.as_ref() != Some(&note) {
                    return;
                }
                match result {
                    Ok((bytes, op)) => match Document::from_bytes(&bytes) {
                        Ok(doc) => {
                            this.open_editor(note, doc, op, cx);
                            this.status = None;
                        }
                        Err(e) => this.status = Some(format!("{}: {e}", note.title).into()),
                    },
                    Err(e) => this.status = Some(e.to_string().into()),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    pub(super) fn expand_ancestors(&mut self, path: &Path) {
        let Some(vault) = self.vault.as_ref() else {
            return;
        };
        let mut dir = path.parent();
        while let Some(d) = dir.filter(|d| *d != vault.root()) {
            self.expanded.insert(d.to_path_buf());
            dir = d.parent();
        }
    }

    /// Opens `note` and selects `range` in it.
    pub(super) fn jump_to(&mut self, note: Note, range: Range<usize>, cx: &mut Context<Self>) {
        // folders above the note are opened so it shows in the sidebar
        for dir in note.path.ancestors().skip(1) {
            self.expanded.insert(dir.to_path_buf());
        }
        if self
            .editor_note
            .as_ref()
            .is_some_and(|n| n.path == note.path)
            && let Some(editor) = self.editor.clone()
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
        let (Some(vault), Some(target), Some(editor)) =
            (&self.vault, &self.editor_note, self.editor.clone())
        else {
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
                if this.editor.as_ref() != Some(&editor) {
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
                    this.search.update(cx, |search, cx| {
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
        if !self.can_close(cx) {
            return false;
        }
        match Vault::open(&root) {
            Ok(vault) => {
                self.close_warned = false;
                self.pending_select = None;
                self.menu = None;
                self.emoji_picker = None;
                self.search_panel = None;
                self.git_panel = None;
                self.git_open = false;
                self.git_toggled = false;
                self.pending_jump = None;
                self.pending_anchor = None;
                self.rename = None;
                self.delete = None;
                self.folder_menu = None;
                self.delete_folder = None;
                self.vault = Some(vault);
                if self.watching {
                    self.start_watching(cx);
                }
                self.db = None;
                self.note_icons.clear();
                self.tag_index = TagIndex::default();
                self.backlinks.clear();
                self.backlink_query = None;
                self.graph_load = None;
                self.tag_task = None;
                self.tag_files.clear();
                self.tag_sync = false;
                self.sidebar_tab = SidebarTab::Notes;
                self.sidebar_tab_anim.reset();
                self.selected_tag = None;
                self.last_selected_tag = None;
                self.tag_drill_anim.reset();
                self.tree = None;
                self.expanded.clear();
                self.search_collapsed.clear();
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
        self.block_menu = None;
        self.table_handle_menu = None;
        self.prop_edit = None;
        self.lightbox = None;
        self.outline_indicator_y = None;
        self.dialog = None;
        self.find_bar = None;
        self.editor = None;
        self.editor_note = None;
        self.backlinks.clear();
        self.backlink_query = None;
        self.editor_sub = None;
        self.selected = None;
        self.remember(|c| c.last_note = None);
        self.save = SaveState::Saved;
        self.save_timer = None;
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
