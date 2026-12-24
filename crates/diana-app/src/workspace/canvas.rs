use super::*;

use crate::canvas::{BoardNoteItem, CanvasEvent, CanvasView, NoteCardPreview};

/// An open vector drawing canvas modal overlay and the editor session it belongs to.
pub(super) struct OpenCanvas {
    pub(super) view: Entity<CanvasView>,
    /// The note editor active when the canvas was opened (receives inserted Markdown or image
    /// cache invalidation on save).
    editor: Entity<Editor>,
    /// Directory of the active note (new drawings are saved to `<note_dir>/assets/`).
    note_dir: PathBuf,
    /// Prevents overlapping writes while a save is already running on a background thread.
    saving: bool,
    /// Last save error (for example a disk conflict), surfaced inside the overlay so the user
    /// keeps their edits instead of losing them.
    pub(super) error: Option<SharedString>,
    _sub: Subscription,
}

impl Workspace {
    fn dismiss_menus_for_canvas(&mut self) {
        self.overlays.menu = None;
        self.overlays.folder_menu = None;
        self.overlays.slash_menu = None;
        self.overlays.link_menu = None;
        self.overlays.dismiss_handle_menus();
        self.overlays.dismiss_table_menus();
    }

    /// Opens a blank drawing canvas for the currently open note. Requires an open note (shows a
    /// status hint otherwise, matching attachment picking).
    pub(super) fn open_new_canvas(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (Some((note, editor)), Some(_vault)) = (self.session.snapshot(), self.vault.as_ref())
        else {
            self.status = Some(tr("drop_open_note").into());
            cx.notify();
            return;
        };
        let Some(note_dir) = note.path.parent().map(Path::to_path_buf) else {
            return;
        };
        self.dismiss_menus_for_canvas();
        let feel = crate::settings::canvas_stroke_feel(cx);
        let view = cx.new(|cx| CanvasView::new_blank(feel, window, cx));
        let sub = cx.subscribe_in(&view, window, |this, _, event: &CanvasEvent, window, cx| {
            this.on_canvas_event(event, window, cx);
        });
        self.overlays.canvas = Some(OpenCanvas {
            view,
            editor,
            note_dir,
            saving: false,
            error: None,
            _sub: sub,
        });
        cx.notify();
    }

    /// Reads an existing Diana canvas `.svg` off the UI thread, parses its embedded metadata, and
    /// opens the canvas overlay for lossless in-place editing. Errors are reported in the status
    /// bar without crashing.
    pub(super) fn open_existing_canvas(
        &mut self,
        path: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (Some((note, editor)), Some(_vault)) = (self.session.snapshot(), self.vault.as_ref())
        else {
            self.status = Some(tr("drop_open_note").into());
            cx.notify();
            return;
        };
        let Some(note_dir) = note.path.parent().map(Path::to_path_buf) else {
            return;
        };
        self.dismiss_menus_for_canvas();
        let path_for_io = path.clone();
        cx.spawn_in(window, async move |this, cx| {
            let loaded = cx
                .background_executor()
                .spawn(async move {
                    let bytes = std::fs::read(&path_for_io)
                        .map_err(|e| format!("{}: {e}", path_for_io.display()))?;
                    let hash = attachment::hash_bytes(&bytes);
                    let text = std::str::from_utf8(&bytes)
                        .map_err(|e| format!("{}: {e}", path_for_io.display()))?;
                    let doc = diana_core::canvas::svg::from_svg(text).map_err(|e| e.to_string())?;
                    Ok::<_, String>((hash, doc))
                })
                .await;
            this.update_in(cx, |this, window, cx| match loaded {
                Ok((hash, doc)) => {
                    if this.session.editor() != Some(&editor) {
                        return;
                    }
                    let view = cx.new(|cx| CanvasView::open_existing(path, hash, doc, window, cx));
                    let sub = cx.subscribe_in(
                        &view,
                        window,
                        |this, _, event: &CanvasEvent, window, cx| {
                            this.on_canvas_event(event, window, cx);
                        },
                    );
                    this.overlays.canvas = Some(OpenCanvas {
                        view,
                        editor,
                        note_dir,
                        saving: false,
                        error: None,
                        _sub: sub,
                    });
                    cx.notify();
                }
                Err(err) => {
                    this.status = Some(err.into());
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    fn on_canvas_event(
        &mut self,
        event: &CanvasEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            CanvasEvent::Closed => {
                if self.overlays.canvas.take().is_some() {
                    self.focus_editor_or_root(window, cx);
                    cx.notify();
                }
            }
            CanvasEvent::CopiedPng | CanvasEvent::Changed | CanvasEvent::OpenNote(_) => {}
            CanvasEvent::SaveFailed(err) => {
                let msg: SharedString = err.clone().into();
                self.status = Some(msg.clone());
                if let Some(open) = self.overlays.canvas.as_mut() {
                    open.saving = false;
                    open.error = Some(msg);
                }
                cx.notify();
            }
            CanvasEvent::Saved {
                svg,
                target_path,
                expected_hash,
                ..
            } => {
                let Some(vault_root) = self.vault.as_ref().map(|v| v.root().to_path_buf()) else {
                    return;
                };
                let Some(open) = self.overlays.canvas.as_mut() else {
                    return;
                };
                if open.saving {
                    return;
                }
                open.saving = true;
                open.error = None;
                let canvas_view = open.view.clone();
                let editor = open.editor.clone();
                let note_dir = open.note_dir.clone();
                let svg_bytes = svg.as_bytes().to_vec();
                let target_path = target_path.clone();
                let expected_hash = *expected_hash;
                cx.notify();

                match target_path {
                    None => {
                        cx.spawn_in(window, async move |this, cx| {
                            let result = cx
                                .background_executor()
                                .spawn(async move {
                                    attachment::store_drawing_now(
                                        &vault_root,
                                        &note_dir,
                                        &svg_bytes,
                                    )
                                })
                                .await;
                            this.update_in(cx, |this, window, cx| match result {
                                Ok(stored) => {
                                    if this
                                        .overlays
                                        .canvas
                                        .as_ref()
                                        .is_some_and(|c| c.view == canvas_view)
                                    {
                                        this.overlays.canvas = None;
                                    }
                                    if this.session.editor() == Some(&editor) {
                                        let markdown = stored.markdown();
                                        editor.update(cx, |e, cx| {
                                            e.insert_attachments(&[markdown], cx)
                                        });
                                    } else {
                                        this.status = Some(tr("note_closed_before_insert").into());
                                    }
                                    this.focus_editor_or_root(window, cx);
                                    cx.notify();
                                }
                                Err(err) => {
                                    let msg: SharedString = err.to_string().into();
                                    this.status = Some(msg.clone());
                                    if let Some(open) = this
                                        .overlays
                                        .canvas
                                        .as_mut()
                                        .filter(|c| c.view == canvas_view)
                                    {
                                        open.saving = false;
                                        open.error = Some(msg);
                                        canvas_view.update(cx, |v, cx| v.mark_save_failed(cx));
                                    }
                                    cx.notify();
                                }
                            })
                            .ok();
                        })
                        .detach();
                    }
                    Some(path) => {
                        let Some(hash) = expected_hash else {
                            let msg: SharedString = attachment::AttachmentError::Conflict(path)
                                .to_string()
                                .into();
                            self.status = Some(msg.clone());
                            if let Some(open) = self.overlays.canvas.as_mut() {
                                open.saving = false;
                                open.error = Some(msg);
                                canvas_view.update(cx, |v, cx| v.mark_save_failed(cx));
                            }
                            cx.notify();
                            return;
                        };
                        let path_for_io = path.clone();
                        cx.spawn_in(window, async move |this, cx| {
                            let result = cx
                                .background_executor()
                                .spawn(async move {
                                    attachment::overwrite_drawing_checked(
                                        &vault_root,
                                        &path_for_io,
                                        hash,
                                        &svg_bytes,
                                    )
                                })
                                .await;
                            this.update_in(cx, |this, window, cx| match result {
                                Ok(_new_hash) => {
                                    if this
                                        .overlays
                                        .canvas
                                        .as_ref()
                                        .is_some_and(|c| c.view == canvas_view)
                                    {
                                        this.overlays.canvas = None;
                                    }
                                    editor.update(cx, |e, cx| e.invalidate_image(&path, cx));
                                    this.focus_editor_or_root(window, cx);
                                    cx.notify();
                                }
                                Err(err) => {
                                    let msg: SharedString = err.to_string().into();
                                    this.status = Some(msg.clone());
                                    if let Some(open) = this
                                        .overlays
                                        .canvas
                                        .as_mut()
                                        .filter(|c| c.view == canvas_view)
                                    {
                                        open.saving = false;
                                        open.error = Some(msg);
                                        canvas_view.update(cx, |v, cx| v.mark_save_failed(cx));
                                    }
                                    cx.notify();
                                }
                            })
                            .ok();
                        })
                        .detach();
                    }
                }
            }
        }
    }

    pub(super) fn render_canvas(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let open = self.overlays.canvas.as_ref()?;
        let error = open.error.clone();
        let t = cx.theme();
        let (danger, popover_bg, border) = (t.danger, t.popover, t.border);
        Some(
            div()
                .id("workspace-canvas-overlay")
                .absolute()
                .inset_0()
                .occlude()
                .child(open.view.clone())
                .when_some(error, |d, msg| {
                    d.child(
                        div()
                            .absolute()
                            .bottom(px(36.0))
                            .left_0()
                            .right_0()
                            .flex()
                            .justify_center()
                            .child(
                                h_flex()
                                    .id("canvas-save-error")
                                    .max_w(px(560.0))
                                    .px_3()
                                    .py_2()
                                    .gap_2()
                                    .items_center()
                                    .rounded(px(8.0))
                                    .bg(popover_bg)
                                    .border_1()
                                    .border_color(danger)
                                    .shadow(crate::popover::menu_shadows(t.is_dark()))
                                    .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                        cx.stop_propagation()
                                    })
                                    .child(div().flex_1().text_xs().text_color(danger).child(msg))
                                    .child(
                                        Button::new("canvas-error-dismiss")
                                            .ghost()
                                            .xsmall()
                                            .icon(IconName::X)
                                            .border_color(border)
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                if let Some(c) = this.overlays.canvas.as_mut() {
                                                    c.error = None;
                                                    cx.notify();
                                                }
                                            })),
                                    ),
                            ),
                    )
                }),
        )
    }

    // ---- standalone boards (Phase 3) ---------------------------------------------------

    /// Creates a new standalone `.svg` board in the active folder (or vault root) and opens it.
    #[cfg(test)]
    pub(super) fn new_board(&mut self, cx: &mut Context<Self>) {
        let Some(vault) = self.vault.as_ref() else {
            return;
        };
        let folder = target_folder(self.session.selected(), vault.root());
        self.create_board_in(folder, cx);
    }

    /// Creates a new standalone `.svg` board inside `folder`, reloads the tree, opens it, and
    /// prompts for an inline rename in the sidebar (matching `create_note_in`).
    pub(super) fn create_board_in(&mut self, folder: PathBuf, cx: &mut Context<Self>) {
        let Some(vault) = self.vault.clone() else {
            return;
        };
        self.overlays.folder_menu = None;
        let feel = crate::settings::canvas_stroke_feel(cx);
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { vault.create_board(&folder, feel) })
                .await;
            this.update(cx, |this, cx| match result {
                Ok(board) => {
                    this.expand_ancestors(&board.path);
                    this.sidebar.tab = SidebarTab::Notes;
                    this.pending_rename = Some(board.clone());
                    this.select_note(board, cx);
                    this.reload(cx);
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

    /// Attaches a loaded standalone `.svg` board into [`NoteSession`] as an embedded `CanvasView`.
    pub(super) fn open_board_session(
        &mut self,
        note: Note,
        doc: diana_core::canvas::CanvasDoc,
        disk_hash: u64,
        cx: &mut Context<Self>,
    ) {
        let Some(vault_root) = self.vault.as_ref().map(|v| v.root().to_path_buf()) else {
            return;
        };
        let board_path = note.path.clone();
        let canvas = cx.new(|cx| CanvasView::open_board(board_path, vault_root, doc, cx));
        let sub = cx.subscribe(&canvas, |this, _, event: &CanvasEvent, cx| {
            this.on_embedded_board_event(event, cx);
        });
        self.session
            .attach_board(note.clone(), canvas, disk_hash, cx_sub_keep(sub));
        self.session.save = SaveState::Saved;
        self.pending_focus = true;
        self.remember(|config| config.last_note = Some(note.path.clone()));
        self.refresh_board_available_notes(cx);
        self.refresh_board_note_previews(cx);
        cx.notify();
    }

    fn on_embedded_board_event(&mut self, event: &CanvasEvent, cx: &mut Context<Self>) {
        match event {
            CanvasEvent::Changed => {
                if self.session.save != SaveState::Saving {
                    self.session.save = SaveState::Dirty;
                }
                self.session.close_warned = false;
                if !self.changing_current_path() {
                    self.schedule_save(cx);
                }
                cx.notify();
            }
            CanvasEvent::Saved { .. } => {
                self.flush_save(cx);
            }
            CanvasEvent::SaveFailed(err) => {
                self.status = Some(err.clone().into());
                cx.notify();
            }
            CanvasEvent::OpenNote(path) => {
                self.restore_note(path, cx);
            }
            CanvasEvent::Closed | CanvasEvent::CopiedPng => {}
        }
    }

    /// Updates the open embedded board's searchable note list from the current vault tree.
    pub(super) fn refresh_board_available_notes(&mut self, cx: &mut Context<Self>) {
        let (Some(board), Some(tree), Some(vault)) = (
            self.session.board().cloned(),
            self.tree.as_ref(),
            self.vault.as_ref(),
        ) else {
            return;
        };
        let items: Vec<BoardNoteItem> = tree
            .all_notes()
            .into_iter()
            .map(|n| {
                let folder = vault
                    .relative_path(&n)
                    .parent()
                    .and_then(|p| p.to_str())
                    .filter(|s| !s.is_empty())
                    .unwrap_or("")
                    .to_owned();
                BoardNoteItem {
                    path: n.path,
                    title: n.title,
                    folder,
                }
            })
            .collect();
        board.update(cx, |view, cx| view.set_available_notes(items, cx));
    }

    /// Reads referenced `.md` notes off the UI thread and updates live [`NoteCardPreview`]s on
    /// the open embedded board.
    pub(super) fn refresh_board_note_previews(&mut self, cx: &mut Context<Self>) {
        let (Some((board_note, board, _)), Some(vault)) =
            (self.session.board_snapshot(), self.vault.clone())
        else {
            return;
        };
        let refs = board.read(cx).referenced_note_paths();
        if refs.is_empty() {
            return;
        }
        let vault_root = vault.root().to_path_buf();
        let board_dir = board_note
            .path
            .parent()
            .map(Path::to_path_buf)
            .unwrap_or_else(|| vault_root.clone());
        cx.spawn(async move |this, cx| {
            let previews = cx
                .background_executor()
                .spawn(async move {
                    let mut map = HashMap::new();
                    for rel in refs {
                        let resolved = diana_core::canvas::resolve_board_note_path(
                            &vault_root,
                            &board_dir,
                            &rel,
                        );
                        let preview = match resolved {
                            Some(abs) if abs.is_file() => {
                                let title = abs
                                    .file_stem()
                                    .and_then(|s| s.to_str())
                                    .unwrap_or("Note")
                                    .to_owned();
                                let excerpt = std::fs::read_to_string(&abs)
                                    .map(|text| diana_core::canvas::extract_note_preview(&text, 8))
                                    .unwrap_or_default();
                                NoteCardPreview {
                                    title,
                                    excerpt,
                                    missing: false,
                                }
                            }
                            _ => {
                                let fallback_title = Path::new(&rel)
                                    .file_stem()
                                    .and_then(|s| s.to_str())
                                    .unwrap_or("Note")
                                    .to_owned();
                                NoteCardPreview {
                                    title: fallback_title,
                                    excerpt: String::new(),
                                    missing: true,
                                }
                            }
                        };
                        map.insert(rel, preview);
                    }
                    map
                })
                .await;
            this.update(cx, |this, cx| {
                if this.session.board() == Some(&board) {
                    board.update(cx, |view, cx| view.set_note_previews(previews, cx));
                }
            })
            .ok();
        })
        .detach();
    }

    /// Handles dropping a sidebar `.md` note onto an open embedded board, inserting a `NoteCard`.
    #[cfg(test)]
    pub(super) fn drop_note_on_board(
        &mut self,
        note: Note,
        drop_pos: Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        self.drop_notes_on_board(vec![note], drop_pos, cx);
    }

    /// Handles dropping one or more sidebar `.md` notes onto an open embedded board, inserting
    /// `NoteCard` elements staggered slightly when multiple notes are dropped together.
    pub(super) fn drop_notes_on_board(
        &mut self,
        notes: Vec<Note>,
        drop_pos: Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        let notes: Vec<Note> = notes.into_iter().filter(|n| !n.is_board()).collect();
        if notes.is_empty() {
            return;
        }
        let Some(board) = self.session.board().cloned() else {
            return;
        };
        cx.spawn(async move |this, cx| {
            let cards = cx
                .background_executor()
                .spawn(async move {
                    notes
                        .into_iter()
                        .map(|note| {
                            let excerpt = std::fs::read_to_string(&note.path)
                                .map(|text| diana_core::canvas::extract_note_preview(&text, 8))
                                .unwrap_or_default();
                            (note.path, note.title, excerpt)
                        })
                        .collect::<Vec<_>>()
                })
                .await;
            this.update(cx, |this, cx| {
                if this.session.board() == Some(&board) {
                    board.update(cx, |view, cx| {
                        for (idx, (path, title, excerpt)) in cards.into_iter().enumerate() {
                            let offset = px(idx as f32 * 28.0);
                            let pos = gpui::point(drop_pos.x + offset, drop_pos.y + offset);
                            view.add_note_card_at_screen(&path, title, excerpt, Some(pos), cx);
                        }
                    });
                }
            })
            .ok();
        })
        .detach();
    }
}

fn cx_sub_keep(sub: Subscription) -> Subscription {
    sub
}
