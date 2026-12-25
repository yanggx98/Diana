use super::*;

impl Workspace {
    /// Opens the emoji picker for `target`, anchored at `at` (or the editor caret when inserting).
    pub(super) fn open_emoji_picker(
        &mut self,
        target: PickerTarget,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_emoji_picker_at(target, None, window, cx);
    }

    pub(super) fn open_emoji_picker_at(
        &mut self,
        target: PickerTarget,
        at: Option<Point<Pixels>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if matches!(target, PickerTarget::Insert) && self.session.editor().is_none() {
            return;
        }
        let anchor = at
            .map(|p| gpui::Bounds::new(p, gpui::size(px(1.0), px(1.0))))
            .or_else(|| {
                self.overlays
                    .menu
                    .as_ref()
                    .map(|(_, p)| gpui::Bounds::new(*p, gpui::size(px(1.0), px(1.0))))
            })
            .or_else(|| {
                self.overlays
                    .folder_menu
                    .as_ref()
                    .map(|(_, p)| gpui::Bounds::new(*p, gpui::size(px(1.0), px(1.0))))
            })
            .or_else(|| {
                self.session
                    .editor()
                    .and_then(|e| e.read(cx).caret_anchor())
            });
        self.overlays.menu = None;
        self.overlays.folder_menu = None;
        let recent = self
            .config_path
            .as_deref()
            .map(|p| Config::load_from(p).recent_emoji)
            .unwrap_or_default();
        let has_icon = match &target {
            PickerTarget::Icon(note) => self.note_icons.contains_key(&note.path),
            PickerTarget::FolderIcon(folder) => self.note_icons.contains_key(folder),
            PickerTarget::CalloutIcon(start) => self
                .session
                .editor()
                .and_then(|e| e.read(cx).callout_header_at(*start))
                .is_some_and(|h| h.icon.is_some()),
            PickerTarget::Insert => false,
        };
        let view = cx.new(|cx| EmojiPicker::new(recent, has_icon, window, cx));
        let sub = cx.subscribe_in(&view, window, |this, _, event: &PickerEvent, window, cx| {
            this.on_picker_event(event, window, cx)
        });
        self.overlays.emoji_picker = Some(OpenPicker {
            view,
            target,
            anchor,
            _sub: sub,
        });
        cx.notify();
    }

    fn on_picker_event(
        &mut self,
        event: &PickerEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(picker) = self.overlays.emoji_picker.take() else {
            return;
        };
        let chosen = match event {
            PickerEvent::Picked(emoji) => Some(Some(emoji.clone())),
            PickerEvent::Removed => Some(None),
            PickerEvent::Closed => None,
        };
        match (picker.target, chosen) {
            (PickerTarget::Insert, Some(Some(emoji))) => {
                self.remember(|c| c.push_recent_emoji(&emoji));
                if let Some(editor) = self.session.editor().cloned() {
                    editor.update(cx, |e, cx| e.insert_text(&emoji, cx));
                }
            }
            (PickerTarget::Icon(note), Some(icon)) => {
                if let Some(emoji) = &icon {
                    self.remember(|c| c.push_recent_emoji(emoji));
                }
                self.set_path_icon(note.path, icon, cx);
            }
            (PickerTarget::FolderIcon(folder), Some(icon)) => {
                if let Some(emoji) = &icon {
                    self.remember(|c| c.push_recent_emoji(emoji));
                }
                self.set_path_icon(folder, icon, cx);
            }
            (PickerTarget::CalloutIcon(start), Some(icon)) => {
                if let Some(emoji) = &icon {
                    self.remember(|c| c.push_recent_emoji(emoji));
                }
                if let Some(editor) = self.session.editor().cloned() {
                    editor.update(cx, |e, cx| {
                        e.update_callout(
                            start,
                            diana_core::callout::CalloutUpdate {
                                icon: Some(icon),
                                ..Default::default()
                            },
                            cx,
                        );
                    });
                }
            }
            _ => {}
        }
        // the focus goes back to the note
        if let Some(editor) = self.session.editor() {
            editor.read(cx).focus_handle(cx).focus(window, cx);
        }
        cx.notify();
    }

    fn set_path_icon(&mut self, path: PathBuf, icon: Option<String>, cx: &mut Context<Self>) {
        let Some(vault) = self.vault.clone() else {
            return;
        };
        let Some(rel) = VaultDb::rel_key(vault.root(), &path) else {
            return;
        };
        let db = self.db.clone();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    let db = match db {
                        Some(db) => db,
                        None => VaultDb::open(vault.root())?,
                    };
                    db.set_icon(&rel, icon.as_deref())?;
                    Ok::<_, diana_core::DbError>((db, icon))
                })
                .await;
            this.update(cx, |this, cx| {
                match result {
                    Ok((db, icon)) => {
                        this.db = Some(db);
                        match icon {
                            Some(icon) => {
                                this.note_icons.insert(path, icon);
                            }
                            None => {
                                this.note_icons.remove(&path);
                            }
                        }
                        this.sync_open_folder_icons(cx);
                    }
                    Err(e) => {
                        this.status = Some(message("save_icon_failed", &[("error", &e)]).into());
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    pub(super) fn render_emoji_picker(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<impl IntoElement + use<>> {
        const GAP: f32 = 4.0;
        const MARGIN: f32 = 8.0;
        let picker = self.overlays.emoji_picker.as_ref()?;
        let view = window.viewport_size();
        let (view_w, view_h) = (f32::from(view.width), f32::from(view.height));
        let (x, y, dy) = if let Some(anchor) = picker.anchor {
            let (top, bottom) = (f32::from(anchor.top()), f32::from(anchor.bottom()));
            let below = bottom + GAP;
            let (y, dy) = if below + crate::emoji_picker::HEIGHT + MARGIN > view_h
                && top - GAP - crate::emoji_picker::HEIGHT >= MARGIN
            {
                (top - GAP - crate::emoji_picker::HEIGHT, 6.0)
            } else {
                (
                    below.min((view_h - crate::emoji_picker::HEIGHT - MARGIN).max(MARGIN)),
                    -6.0,
                )
            };
            let x = f32::from(anchor.left())
                .min((view_w - crate::emoji_picker::WIDTH - MARGIN).max(MARGIN))
                .max(MARGIN);
            (x, y, dy)
        } else {
            (
                ((view_w - crate::emoji_picker::WIDTH) * 0.5).max(MARGIN),
                ((view_h - crate::emoji_picker::HEIGHT) * 0.5).max(MARGIN),
                6.0,
            )
        };
        let close =
            |this: &mut Self, _: &MouseDownEvent, _: &mut Window, cx: &mut Context<Self>| {
                this.overlays.emoji_picker = None;
                cx.notify();
            };
        Some(
            div()
                .absolute()
                .inset_0()
                .occlude()
                // transparent backdrop consistent with other menus: clicking outside closes it
                .on_mouse_down(MouseButton::Left, cx.listener(close))
                .on_mouse_down(MouseButton::Right, cx.listener(close))
                .child(crate::popover::pop_in_at(
                    div()
                        .absolute()
                        .left(px(x))
                        .top(px(y))
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
                        .child(picker.view.clone()),
                    "emoji-picker-pop",
                    px(x),
                    px(y),
                    px(0.0),
                    px(dy),
                )),
        )
    }
}
