use super::*;

impl SettingsView {
    pub(super) fn render_attachments(
        &mut self,
        mut content: gpui::Stateful<gpui::Div>,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        content = content.child(Self::section(
            None,
            vec![self.render_attachments_section(cx).into_any_element()],
            cx,
        ));
        content
    }

    pub(super) fn scan_unused_attachments(&mut self, cx: &mut Context<Self>) {
        let vault = active_vault(cx);
        let Some(root) = vault.root else {
            self.unused_scanned = true;
            self.unused_scanning = false;
            self.unused_items.clear();
            self.unused_selected.clear();
            self.unused_preview = None;
            self.unused_error = None;
            cx.notify();
            return;
        };
        let unsaved = vault.unsaved;
        self.unused_scanned = true;
        self.unused_scanning = true;
        self.unused_error = None;
        self.unused_status = None;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let items = cx
                .background_executor()
                .spawn(async move { diana_core::attachment::find_unused_images(&root, &unsaved) })
                .await;
            this.update(cx, |this, cx| {
                this.unused_scanning = false;
                this.unused_selected = items.iter().map(|i| i.path.clone()).collect();
                this.unused_preview = (!items.is_empty()).then_some(0);
                this.unused_items = items;
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn trash_selected_unused(&mut self, cx: &mut Context<Self>) {
        if self.unused_scanning || self.unused_trashing || self.unused_selected.is_empty() {
            return;
        }
        let Some(root) = active_vault(cx).root else {
            return;
        };
        let paths: Vec<PathBuf> = self
            .unused_items
            .iter()
            .filter(|i| self.unused_selected.contains(&i.path))
            .map(|i| i.path.clone())
            .collect();
        let trashed_set: HashSet<PathBuf> = paths.iter().cloned().collect();
        self.unused_trashing = true;
        self.unused_error = None;
        self.unused_status = None;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { diana_core::attachment::trash_attachments(&root, &paths) })
                .await;
            this.update(cx, |this, cx| {
                this.unused_trashing = false;
                match result {
                    Ok(count) => {
                        this.unused_items.retain(|i| !trashed_set.contains(&i.path));
                        this.unused_selected.retain(|p| !trashed_set.contains(p));
                        this.unused_preview = if this.unused_items.is_empty() {
                            None
                        } else {
                            Some(
                                this.unused_preview
                                    .unwrap_or(0)
                                    .min(this.unused_items.len().saturating_sub(1)),
                            )
                        };
                        this.unused_status =
                            Some(message("unused_trashed_status", &[("count", &count)]).into());
                    }
                    Err(e) => {
                        this.unused_error = Some(e.to_string().into());
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn render_attachments_section(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let t = cx.theme();
        let (border, bg, muted, hover, primary, danger, radius) = (
            t.border,
            t.background,
            t.muted_foreground,
            t.list_hover,
            t.primary,
            t.danger,
            t.radius,
        );
        let has_vault = active_vault(cx).root.is_some();
        let total_count = self.unused_items.len();
        let total_bytes: u64 = self.unused_items.iter().map(|i| i.bytes).sum();
        let selected_count = self.unused_selected.len();
        let all_selected = total_count > 0 && selected_count == total_count;
        let scanning = self.unused_scanning;
        let trashing = self.unused_trashing;

        let subtitle = if !has_vault {
            tr("unused_no_vault").to_owned()
        } else if scanning {
            tr("unused_scanning").to_owned()
        } else if total_count == 0 {
            tr("unused_empty_hint").to_owned()
        } else {
            let size_text = format_bytes(total_bytes);
            message(
                "unused_summary",
                &[("count", &total_count), ("size", &size_text)],
            )
        };

        let header = h_flex()
            .items_center()
            .justify_between()
            .gap_3()
            .child(
                v_flex()
                    .min_w(px(0.0))
                    .gap_0p5()
                    .child(
                        div()
                            .text_sm()
                            .font_medium()
                            .child(tr("unused_attachments")),
                    )
                    .child(div().text_xs().text_color(muted).child(subtitle)),
            )
            .child(
                Button::new("settings-unused-rescan")
                    .ghost()
                    .small()
                    .icon(IconName::RefreshCw)
                    .label(tr("unused_rescan"))
                    .disabled(!has_vault || scanning || trashing)
                    .on_click(cx.listener(|this, _, _, cx| this.scan_unused_attachments(cx))),
            );

        let body = if !has_vault {
            div()
                .py_6()
                .text_xs()
                .text_color(muted)
                .child(tr("unused_no_vault"))
                .into_any_element()
        } else if scanning {
            div()
                .h(px(220.0))
                .flex()
                .items_center()
                .justify_center()
                .text_sm()
                .text_color(muted)
                .child(tr("unused_scanning"))
                .into_any_element()
        } else if total_count == 0 {
            v_flex()
                .h(px(180.0))
                .items_center()
                .justify_center()
                .gap_2()
                .rounded(radius)
                .border_1()
                .border_color(border.opacity(0.6))
                .child(Icon::new(IconName::Check).size_5().text_color(primary))
                .child(
                    div()
                        .text_xs()
                        .text_color(muted)
                        .child(tr("unused_empty_hint")),
                )
                .into_any_element()
        } else {
            let preview_item = self
                .unused_preview
                .and_then(|idx| self.unused_items.get(idx))
                .cloned();
            let list_rows = self.unused_items.iter().enumerate().map(|(ix, item)| {
                let checked = self.unused_selected.contains(&item.path);
                let is_preview = self.unused_preview == Some(ix);
                let toggle_path = item.path.clone();
                let size_str = format_bytes(item.bytes);
                h_flex()
                    .id(("settings-unused-item", ix))
                    .h(px(44.0))
                    .px_2()
                    .gap_2()
                    .items_center()
                    .rounded(radius)
                    .cursor_pointer()
                    .when(is_preview, |d| d.bg(hover))
                    .hover(move |d| d.bg(hover))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.unused_preview = Some(ix);
                        cx.notify();
                    }))
                    .child(
                        div()
                            .id(("settings-unused-check", ix))
                            .flex()
                            .items_center()
                            .justify_center()
                            .size(px(16.0))
                            .rounded(px(4.0))
                            .border_1()
                            .border_color(if checked { primary } else { border })
                            .when(checked, |d| d.bg(primary))
                            .when(checked, |d| {
                                d.child(
                                    Icon::new(IconName::Check)
                                        .size_3()
                                        .text_color(t.primary_foreground),
                                )
                            })
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .on_click(cx.listener(move |this, _, _, cx| {
                                cx.stop_propagation();
                                if !this.unused_selected.remove(&toggle_path) {
                                    this.unused_selected.insert(toggle_path.clone());
                                }
                                this.unused_preview = Some(ix);
                                cx.notify();
                            })),
                    )
                    .child(
                        div()
                            .size(px(28.0))
                            .flex_none()
                            .rounded(px(4.0))
                            .overflow_hidden()
                            .border_1()
                            .border_color(border)
                            .bg(bg)
                            .child(
                                img(item.path.clone())
                                    .size_full()
                                    .object_fit(gpui::ObjectFit::Contain),
                            ),
                    )
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w(px(0.0))
                            .child(div().truncate().text_xs().child(item.relative.clone()))
                            .child(div().text_xs().text_color(muted).child(size_str)),
                    )
            });

            let preview_pane = v_flex()
                .w(px(210.0))
                .flex_none()
                .h_full()
                .p_3()
                .gap_2()
                .rounded(radius)
                .border_1()
                .border_color(border)
                .bg(bg)
                .items_center()
                .justify_center()
                .when_some(preview_item, |d, item| {
                    let size_str = format_bytes(item.bytes);
                    d.child(
                        div()
                            .flex_1()
                            .w_full()
                            .min_h(px(0.0))
                            .flex()
                            .items_center()
                            .justify_center()
                            .overflow_hidden()
                            .child(
                                img(item.path.clone())
                                    .max_w_full()
                                    .max_h(px(210.0))
                                    .object_fit(gpui::ObjectFit::Contain),
                            ),
                    )
                    .child(
                        v_flex()
                            .w_full()
                            .gap_0p5()
                            .child(
                                div()
                                    .truncate()
                                    .text_xs()
                                    .font_medium()
                                    .child(item.relative),
                            )
                            .child(div().text_xs().text_color(muted).child(size_str)),
                    )
                });

            let trash_label = if trashing {
                tr("unused_trashing").to_owned()
            } else {
                message("unused_trash_selected", &[("count", &selected_count)])
            };

            v_flex()
                .gap_3()
                .child(
                    h_flex()
                        .h(px(280.0))
                        .gap_3()
                        .child(
                            v_flex()
                                .id("settings-unused-list")
                                .flex_1()
                                .min_w(px(0.0))
                                .h_full()
                                .overflow_y_scroll()
                                .gap_1()
                                .children(list_rows),
                        )
                        .child(preview_pane),
                )
                .child(
                    h_flex()
                        .items_center()
                        .justify_between()
                        .pt_2()
                        .border_t_1()
                        .border_color(border.opacity(0.65))
                        .child(
                            Button::new("settings-unused-toggle-all")
                                .ghost()
                                .small()
                                .disabled(scanning || trashing)
                                .label(if all_selected {
                                    tr("unused_deselect_all")
                                } else {
                                    tr("unused_select_all")
                                })
                                .on_click(cx.listener(|this, _, _, cx| {
                                    if this.unused_selected.len() == this.unused_items.len() {
                                        this.unused_selected.clear();
                                    } else {
                                        this.unused_selected = this
                                            .unused_items
                                            .iter()
                                            .map(|i| i.path.clone())
                                            .collect();
                                    }
                                    cx.notify();
                                })),
                        )
                        .child(
                            Button::new("settings-unused-trash")
                                .danger()
                                .small()
                                .disabled(scanning || trashing || selected_count == 0)
                                .label(trash_label)
                                .on_click(
                                    cx.listener(|this, _, _, cx| this.trash_selected_unused(cx)),
                                ),
                        ),
                )
                .into_any_element()
        };

        v_flex()
            .py_3()
            .gap_3()
            .child(header)
            .when_some(self.unused_status.clone(), |d, msg| {
                d.child(div().text_xs().text_color(primary).child(msg))
            })
            .when_some(self.unused_error.clone(), |d, err| {
                d.child(div().text_xs().text_color(danger).child(err))
            })
            .child(body)
    }
}
