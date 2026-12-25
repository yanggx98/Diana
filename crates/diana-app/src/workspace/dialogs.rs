use super::*;

impl Workspace {
    /// The whole window while no folder is open: just a centered prompt to open one.
    pub(super) fn render_welcome(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let t = cx.theme();
        v_flex()
            .size_full()
            .bg(t.background)
            .text_color(t.foreground)
            .child(TitleBar::new().bg(t.background).border_b_0())
            .child(
                v_flex()
                    .flex_1()
                    .items_center()
                    .justify_center()
                    .gap_3()
                    .child(
                        div()
                            .text_color(t.muted_foreground)
                            .child(tr("open_notes_folder")),
                    )
                    .when_some(self.status.clone(), |d, status| {
                        d.child(div().text_sm().text_color(t.danger).child(status))
                    })
                    .child(
                        Button::new("open-folder-empty")
                            .small()
                            .child(icon_with_label(IconName::Folder, tr("open_folder")))
                            .on_click(
                                cx.listener(|this, _, window, cx| this.choose_folder(window, cx)),
                            ),
                    ),
            )
    }

    pub(super) fn render_dialog(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let dialog = self.overlays.dialog?;
        let (title, body) = match dialog {
            ConflictDialog::Removed => (tr("file_removed"), tr("file_removed_hint")),
            ConflictDialog::Changed => (tr("file_changed"), tr("file_changed_hint")),
        };
        let second = if dialog == ConflictDialog::Removed {
            Button::new("dialog-close-note")
                .ghost()
                .label(tr("close_note"))
                .on_click(cx.listener(|this, _, _, cx| this.close_note(cx)))
        } else {
            Button::new("dialog-reload")
                .ghost()
                .label(tr("reload_disk"))
                .on_click(cx.listener(|this, _, _, cx| this.reload_from_disk(cx)))
        };
        let t = cx.theme();
        let content = v_flex()
            .gap_3()
            .child(div().font_medium().child(title))
            .child(div().text_sm().text_color(t.muted_foreground).child(body))
            .child(
                h_flex()
                    .justify_end()
                    .gap_2()
                    .child(
                        Button::new("dialog-keep")
                            .ghost()
                            .label(tr("keep_editing"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.overlays.dialog = None;
                                cx.notify();
                            })),
                    )
                    .child(second),
            );
        Some(self.modal(cx, content))
    }

    /// The right-click menu of a note, over a backdrop that closes it when clicked.
    pub(super) fn render_menu(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let (note, at) = self.overlays.menu.clone()?;
        let t = cx.theme();
        let hover = t.list_hover;
        let item = |id: &'static str, name: IconName, label: &'static str| {
            h_flex()
                .id(id)
                .h(px(28.0))
                .px_2()
                .gap_2()
                .items_center()
                .rounded(t.radius)
                .cursor_pointer()
                .text_sm()
                .hover(move |d| d.bg(hover))
                .child(icon(name))
                .child(div().flex_1().min_w(px(0.0)).truncate().child(label))
        };
        let (rename_note, icon_note, reveal_note, delete_note) =
            (note.clone(), note.clone(), note.clone(), note);
        let close =
            |this: &mut Self, _: &MouseDownEvent, _: &mut Window, cx: &mut Context<Self>| {
                this.overlays.menu = None;
                cx.notify();
            };
        Some(
            div()
                .absolute()
                .inset_0()
                .occlude()
                .on_mouse_down(MouseButton::Left, cx.listener(close))
                .on_mouse_down(MouseButton::Right, cx.listener(close))
                .child(crate::popover::pop_in_at(
                    crate::popover::surface(
                        v_flex().absolute().left(at.x).top(at.y).w(px(216.0)).p_1(),
                        cx,
                    )
                    // a click inside the menu must not reach the backdrop
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(
                        item("menu-rename", IconName::Pencil, tr("rename")).on_click(cx.listener(
                            move |this, _, window, cx| {
                                this.start_rename(rename_note.clone(), window, cx)
                            },
                        )),
                    )
                    .child(
                        item("menu-icon", IconName::Sticker, tr("set_icon_ellipsis")).on_click(
                            cx.listener(move |this, _, window, cx| {
                                this.open_emoji_picker(
                                    PickerTarget::Icon(icon_note.clone()),
                                    window,
                                    cx,
                                )
                            }),
                        ),
                    )
                    .child(
                        item(
                            "menu-reveal",
                            IconName::FolderOpen,
                            tr("open_in_file_explorer"),
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.overlays.menu = None;
                            cx.reveal_path(&reveal_note.path);
                            cx.notify();
                        })),
                    )
                    .child(
                        item("menu-delete", IconName::Trash, tr("move_to_trash")).on_click(
                            cx.listener(move |this, _, _, cx| {
                                this.overlays.menu = None;
                                this.overlays.delete = Some(delete_note.clone());
                                cx.notify();
                            }),
                        ),
                    ),
                    "note-menu-pop",
                    at.x,
                    at.y,
                    px(0.0),
                    px(-5.0),
                )),
        )
    }

    /// The right-click menu when multiple notes are selected in the sidebar.
    pub(super) fn render_multi_menu(
        &self,
        cx: &mut Context<Self>,
    ) -> Option<impl IntoElement + use<>> {
        let (notes, at) = self.overlays.multi_menu.clone()?;
        let count = notes.len();
        let t = cx.theme();
        let hover = t.list_hover;
        let close =
            |this: &mut Self, _: &MouseDownEvent, _: &mut Window, cx: &mut Context<Self>| {
                this.overlays.multi_menu = None;
                cx.notify();
            };
        Some(
            div()
                .absolute()
                .inset_0()
                .occlude()
                .on_mouse_down(MouseButton::Left, cx.listener(close))
                .on_mouse_down(MouseButton::Right, cx.listener(close))
                .child(crate::popover::pop_in_at(
                    crate::popover::surface(
                        v_flex().absolute().left(at.x).top(at.y).w(px(216.0)).p_1(),
                        cx,
                    )
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(
                        h_flex()
                            .id("multi-menu-delete")
                            .h(px(28.0))
                            .px_2()
                            .gap_2()
                            .items_center()
                            .rounded(t.radius)
                            .cursor_pointer()
                            .text_sm()
                            .hover(move |d| d.bg(hover))
                            .child(icon(IconName::Trash))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w(px(0.0))
                                    .truncate()
                                    .child(message("trash_notes_action", &[("count", &count)])),
                            )
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.overlays.multi_menu = None;
                                this.overlays.delete_notes = Some(notes.clone());
                                cx.notify();
                            })),
                    ),
                    "multi-note-menu-pop",
                    at.x,
                    at.y,
                    px(0.0),
                    px(-5.0),
                )),
        )
    }

    /// A dialog box centred over a dimmed backdrop.
    fn modal(&self, cx: &App, content: impl IntoElement) -> gpui::AnimationElement<gpui::Div> {
        crate::popover::backdrop_fade_in(
            div()
                .absolute()
                .inset_0()
                .occlude()
                .flex()
                .items_center()
                .justify_center()
                .child(crate::popover::pop_in_offset(
                    crate::popover::dialog_surface(v_flex().w(px(380.0)).gap_3().p_4(), cx)
                        .child(content),
                    "modal-card-pop",
                    8.0,
                    crate::popover::DIALOG_DURATION,
                )),
            "modal-backdrop-fade",
            0.4,
        )
    }

    pub(super) fn render_folder_menu(
        &self,
        cx: &mut Context<Self>,
    ) -> Option<impl IntoElement + use<>> {
        let (folder, at) = self.overlays.folder_menu.clone()?;
        let is_root = self
            .vault
            .as_ref()
            .is_some_and(|v| v.root() == folder.as_path());
        let t = cx.theme();
        let hover = t.list_hover;
        let item = |id: &'static str, name: IconName, label: &'static str| {
            h_flex()
                .id(id)
                .h(px(28.0))
                .px_2()
                .gap_2()
                .items_center()
                .rounded(t.radius)
                .cursor_pointer()
                .text_sm()
                .hover(move |d| d.bg(hover))
                .child(icon(name))
                .child(div().flex_1().min_w(px(0.0)).truncate().child(label))
        };
        let (
            open_page,
            note_in,
            board_in,
            folder_in,
            rename_folder,
            icon_folder,
            reveal_folder,
            delete_folder,
        ) = (
            folder.clone(),
            folder.clone(),
            folder.clone(),
            folder.clone(),
            folder.clone(),
            folder.clone(),
            folder.clone(),
            folder,
        );
        let close =
            |this: &mut Self, _: &MouseDownEvent, _: &mut Window, cx: &mut Context<Self>| {
                this.overlays.folder_menu = None;
                cx.notify();
            };
        Some(
            div()
                .absolute()
                .inset_0()
                .occlude()
                .on_mouse_down(MouseButton::Left, cx.listener(close))
                .on_mouse_down(MouseButton::Right, cx.listener(close))
                .child(crate::popover::pop_in_at(
                    crate::popover::surface(
                        v_flex().absolute().left(at.x).top(at.y).w(px(216.0)).p_1(),
                        cx,
                    )
                    // a click inside the menu must not reach the backdrop
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(
                        item(
                            "fmenu-open-page",
                            IconName::LayoutGrid,
                            tr("open_folder_page"),
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.overlays.folder_menu = None;
                            this.select_folder(open_page.clone(), cx);
                        })),
                    )
                    .child(item("fmenu-note", IconName::Plus, tr("new_note")).on_click(
                        cx.listener(move |this, _, _, cx| {
                            if !is_root {
                                this.sidebar.expanded.insert(note_in.clone());
                            }
                            this.create_note_in(note_in.clone(), cx)
                        }),
                    ))
                    .child(
                        item("fmenu-board", IconName::LayoutDashboard, tr("new_board")).on_click(
                            cx.listener(move |this, _, _, cx| {
                                if !is_root {
                                    this.sidebar.expanded.insert(board_in.clone());
                                }
                                this.create_board_in(board_in.clone(), cx)
                            }),
                        ),
                    )
                    .child(
                        item("fmenu-folder", IconName::Folder, tr("new_folder")).on_click(
                            cx.listener(move |this, _, window, cx| {
                                if !is_root {
                                    this.sidebar.expanded.insert(folder_in.clone());
                                }
                                this.start_new_folder(folder_in.clone(), window, cx)
                            }),
                        ),
                    )
                    .when(!is_root, |d| {
                        d.child(
                            item("fmenu-rename", IconName::Pencil, tr("rename")).on_click(
                                cx.listener(move |this, _, window, cx| {
                                    this.start_rename_folder(rename_folder.clone(), window, cx)
                                }),
                            ),
                        )
                        .child(
                            item("fmenu-icon", IconName::Sticker, tr("set_icon_ellipsis"))
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.open_emoji_picker(
                                        PickerTarget::FolderIcon(icon_folder.clone()),
                                        window,
                                        cx,
                                    )
                                })),
                        )
                    })
                    .child(
                        item(
                            "fmenu-reveal",
                            IconName::FolderOpen,
                            tr("open_in_file_explorer"),
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.overlays.folder_menu = None;
                            cx.reveal_path(&reveal_folder);
                            cx.notify();
                        })),
                    )
                    .when(!is_root, |d| {
                        d.child(
                            item("fmenu-delete", IconName::Trash, tr("move_to_trash")).on_click(
                                cx.listener(move |this, _, _, cx| {
                                    this.overlays.folder_menu = None;
                                    this.overlays.delete_folder = Some(delete_folder.clone());
                                    cx.notify();
                                }),
                            ),
                        )
                    }),
                    "folder-menu-pop",
                    at.x,
                    at.y,
                    px(0.0),
                    px(-5.0),
                )),
        )
    }

    pub(super) fn render_delete_folder(
        &self,
        cx: &mut Context<Self>,
    ) -> Option<impl IntoElement + use<>> {
        let folder = self.overlays.delete_folder.as_ref()?;
        let name = folder
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let notes = self
            .tree
            .as_ref()
            .and_then(|t| t.find_folder(folder))
            .map_or(0, Folder::note_count);
        let detail = match notes {
            0 => tr("empty_folder_trash").to_owned(),
            1 => tr("one_note_folder_trash").to_owned(),
            n => message("folder_trash_count", &[("count", &n)]),
        };
        let muted = cx.theme().muted_foreground;
        let content = v_flex()
            .gap_3()
            .child(
                div()
                    .font_medium()
                    .child(message("trash_folder_question", &[("name", &name)])),
            )
            .child(div().text_sm().text_color(muted).child(detail))
            .child(
                h_flex()
                    .justify_end()
                    .gap_2()
                    .child(
                        Button::new("delete-folder-cancel")
                            .ghost()
                            .label(tr("cancel"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.overlays.delete_folder = None;
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("delete-folder-ok")
                            .danger()
                            .label(tr("move_to_trash"))
                            .on_click(cx.listener(|this, _, _, cx| this.commit_delete_folder(cx))),
                    ),
            );
        Some(self.modal(cx, content))
    }

    pub(super) fn render_delete(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let note = self.overlays.delete.as_ref()?;
        let muted = cx.theme().muted_foreground;
        let content = v_flex()
            .gap_3()
            .child(
                div()
                    .font_medium()
                    .child(message("trash_note_question", &[("name", &note.title)])),
            )
            .child(
                div()
                    .text_sm()
                    .text_color(muted)
                    .child(tr("note_trash_hint")),
            )
            .child(
                h_flex()
                    .justify_end()
                    .gap_2()
                    .child(
                        Button::new("delete-cancel")
                            .ghost()
                            .label(tr("cancel"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.overlays.delete = None;
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("delete-ok")
                            .danger()
                            .label(tr("move_to_trash"))
                            .on_click(cx.listener(|this, _, _, cx| this.commit_delete(cx))),
                    ),
            );
        Some(self.modal(cx, content))
    }

    pub(super) fn render_delete_notes(
        &self,
        cx: &mut Context<Self>,
    ) -> Option<impl IntoElement + use<>> {
        let notes = self.overlays.delete_notes.as_ref()?;
        let count = notes.len();
        let muted = cx.theme().muted_foreground;
        let content = v_flex()
            .gap_3()
            .child(
                div()
                    .font_medium()
                    .child(message("trash_notes_question", &[("count", &count)])),
            )
            .child(
                div()
                    .text_sm()
                    .text_color(muted)
                    .child(tr("trash_notes_hint")),
            )
            .child(
                h_flex()
                    .justify_end()
                    .gap_2()
                    .child(
                        Button::new("delete-notes-cancel")
                            .ghost()
                            .label(tr("cancel"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.overlays.delete_notes = None;
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("delete-notes-ok")
                            .danger()
                            .label(tr("move_to_trash"))
                            .on_click(cx.listener(|this, _, _, cx| this.commit_delete_notes(cx))),
                    ),
            );
        Some(self.modal(cx, content))
    }
}
