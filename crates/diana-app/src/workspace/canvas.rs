use super::*;

use crate::canvas::{CanvasEvent, CanvasView};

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
            CanvasEvent::CopiedPng => {}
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
}
