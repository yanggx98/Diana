use super::*;

impl SettingsView {
    pub(super) fn render_emoji(
        &mut self,
        mut content: gpui::Stateful<gpui::Div>,
        scale: f32,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let fluent = self
            .vendor_pack_row(
                "Microsoft Fluent",
                &[
                    ("fluent-3d", "3D"),
                    ("fluent-color", tr("color")),
                    ("fluent-flat", tr("flat")),
                ],
                self.fluent_tab,
                |this, id| this.fluent_tab = id,
                cx,
            )
            .into_any_element();
        let google = self
            .vendor_pack_row(
                "Google",
                &[("noto", "Noto"), ("blobmoji", "Blob")],
                self.google_tab,
                |this, id| this.google_tab = id,
                cx,
            )
            .into_any_element();
        let twemoji = self
            .vendor_pack_row("Twitter Twemoji", &[], "twemoji", |_, _| {}, cx)
            .into_any_element();
        content = content
            .child(Self::section(
                None,
                vec![Self::emoji_preview_row(scale, cx).into_any_element()],
                cx,
            ))
            .child(Self::section(
                Some(tr("emoji_packs")),
                vec![fluent, google, twemoji],
                cx,
            ));
        content
    }

    fn emoji_preview_row(scale: f32, cx: &App) -> impl IntoElement {
        let active = emoji_packs::active_id(cx);
        let mut preview = h_flex().items_center().gap_2p5();
        for sample in ["😀", "🚀", "📚", "🎉"] {
            preview = preview.child(match emoji_packs::image_for_size(sample, 20.0, scale, cx) {
                Some(image) => img(image)
                    .size(px(20.0))
                    .object_fit(gpui::ObjectFit::Contain)
                    .into_any_element(),
                None => div().text_lg().child(sample).into_any_element(),
            });
        }

        let mut options = div().flex().flex_wrap().items_center().gap_1p5().child(
            Button::new("emoji-source-system")
                .ghost()
                .xsmall()
                .label(tr("system_emoji"))
                .selected(active.is_none())
                .on_click(|_, _, cx| emoji_packs::select(None, cx)),
        );

        for pack in emoji_packs::PACKS {
            if emoji_packs::is_installed(pack.id) {
                let id = pack.id;
                let short = match id {
                    "fluent-3d" => "Fluent 3D",
                    "fluent-color" => "Fluent Color",
                    "fluent-flat" => "Fluent Flat",
                    "noto" => "Noto",
                    "blobmoji" => "Blob",
                    "twemoji" => "Twemoji",
                    _ => pack.name,
                };
                options = options.child(
                    Button::new(format!("emoji-source-{id}"))
                        .ghost()
                        .xsmall()
                        .label(short)
                        .selected(active == Some(id))
                        .on_click(move |_, _, cx| emoji_packs::select(Some(id), cx)),
                );
            }
        }

        v_flex()
            .gap_3()
            .py_3()
            .child(
                h_flex()
                    .items_center()
                    .justify_between()
                    .gap_4()
                    .child(div().text_sm().font_medium().child(tr("active_style")))
                    .child(preview),
            )
            .child(options)
    }

    fn pack_info(id: &str) -> Option<&'static emoji_packs::PackInfo> {
        emoji_packs::PACKS.iter().find(|p| p.id == id)
    }

    fn vendor_pack_row(
        &self,
        vendor: &'static str,
        tabs: &[(&'static str, &'static str)],
        selected_id: &'static str,
        on_tab: impl Fn(&mut Self, &'static str) + 'static + Copy,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let t = cx.theme();
        let Some(pack) = Self::pack_info(selected_id) else {
            return div().into_any_element();
        };
        let active = emoji_packs::active_id(cx) == Some(selected_id);
        let installed = emoji_packs::is_installed(selected_id);
        let dl = emoji_packs::download_state(selected_id, cx);

        let tab_bar = (!tabs.is_empty()).then(|| {
            let mut bar = Self::segmented_box(cx);
            for &(tab_id, label) in tabs {
                let is_sel = tab_id == selected_id;
                let has_pack = emoji_packs::is_installed(tab_id);
                let text = if has_pack {
                    format!("{label} •")
                } else {
                    label.to_owned()
                };
                bar = bar.child(
                    Button::new(format!("emoji-tab-{tab_id}"))
                        .ghost()
                        .xsmall()
                        .label(text)
                        .selected(is_sel)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            on_tab(this, tab_id);
                            cx.notify();
                        })),
                );
            }
            bar
        });

        let subtitle = match &dl {
            Some(DownloadState::Downloading { done, total }) => {
                let pct = (*done * 100).checked_div(*total).unwrap_or(0);
                div()
                    .text_xs()
                    .text_color(t.muted_foreground)
                    .child(message(
                        "downloading",
                        &[("percent", &pct), ("done", &done), ("total", &total)],
                    ))
            }
            Some(DownloadState::Failed(err)) => div()
                .text_xs()
                .text_color(t.danger)
                .truncate()
                .child(message("download_failed", &[("error", err)])),
            None if active => div()
                .text_xs()
                .text_color(t.primary)
                .truncate()
                .child(format!(
                    "{} · {} · {}",
                    pack.description,
                    pack.license,
                    tr("active")
                )),
            None if installed => div()
                .text_xs()
                .text_color(t.muted_foreground)
                .truncate()
                .child(format!(
                    "{} · {} · {}",
                    pack.description,
                    pack.license,
                    tr("installed")
                )),
            None => div()
                .text_xs()
                .text_color(t.muted_foreground)
                .truncate()
                .child(format!("{} · {}", pack.description, pack.license)),
        };

        let progress_bar = match &dl {
            Some(DownloadState::Downloading { done, total }) => {
                let pct = if *total > 0 {
                    (*done as f32 / *total as f32).clamp(0.0, 1.0)
                } else {
                    0.0
                };
                Some(
                    div()
                        .mt_2()
                        .h(px(4.0))
                        .w_full()
                        .rounded_full()
                        .bg(t.muted)
                        .overflow_hidden()
                        .child(div().h_full().w(relative(pct)).bg(t.primary)),
                )
            }
            _ => None,
        };

        let actions = match dl {
            Some(DownloadState::Downloading { .. }) => {
                Button::new(format!("emoji-cancel-{selected_id}"))
                    .ghost()
                    .small()
                    .label(tr("cancel"))
                    .on_click(move |_, _, cx| emoji_packs::cancel_download(selected_id, cx))
                    .into_any_element()
            }
            _ if installed => h_flex()
                .items_center()
                .gap_1()
                .when(!active, |row| {
                    row.child(
                        Button::new(format!("emoji-use-{selected_id}"))
                            .ghost()
                            .small()
                            .label(tr("use"))
                            .on_click(move |_, _, cx| emoji_packs::select(Some(selected_id), cx)),
                    )
                })
                .child(
                    Button::new(format!("emoji-remove-{selected_id}"))
                        .ghost()
                        .small()
                        .icon(IconName::Trash)
                        .tooltip(tr("remove_pack"))
                        .on_click(move |_, _, cx| emoji_packs::remove(selected_id, cx)),
                )
                .into_any_element(),
            Some(DownloadState::Failed(_)) | None => {
                Button::new(format!("emoji-download-{selected_id}"))
                    .ghost()
                    .small()
                    .label(if dl.is_some() {
                        tr("retry")
                    } else {
                        tr("download")
                    })
                    .on_click(move |_, _, cx| emoji_packs::start_download(selected_id, cx))
                    .into_any_element()
            }
        };

        v_flex()
            .py_3p5()
            .gap_1p5()
            .child(
                h_flex()
                    .items_center()
                    .justify_between()
                    .gap_3()
                    .child(div().text_sm().font_medium().child(vendor))
                    .children(tab_bar),
            )
            .child(
                h_flex()
                    .items_center()
                    .justify_between()
                    .gap_3()
                    .child(div().flex_1().min_w(px(0.0)).child(subtitle))
                    .child(actions),
            )
            .children(progress_bar)
            .into_any_element()
    }
}
