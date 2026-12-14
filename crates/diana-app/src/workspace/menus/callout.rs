use super::*;

impl Workspace {
    pub(in crate::workspace) fn apply_callout_settings(
        &mut self,
        start: usize,
        update: CalloutUpdate,
        cx: &mut Context<Self>,
    ) {
        if let (Some((index, _)), Some(editor)) =
            (self.overlays.block_menu, self.session.editor().cloned())
        {
            editor.update(cx, |editor, cx| {
                if editor
                    .callout_for_block(index)
                    .is_some_and(|(current, _)| current == start)
                {
                    editor.update_callout(start, update, cx);
                }
            });
        }
        cx.notify();
    }

    pub(in crate::workspace) fn render_callout_settings(
        &self,
        start: usize,
        header: CalloutHeader,
        at: Point<Pixels>,
        page: BlockMenuPage,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let t = cx.theme();
        let (dark, muted, muted_bg, hover, fg, border, radius) = (
            t.is_dark(),
            t.muted_foreground,
            t.muted,
            t.list_hover,
            t.foreground,
            t.border,
            t.radius,
        );
        let (title, back) = match page {
            BlockMenuPage::CalloutType => ("callout_type", BlockMenuPage::Callout),
            BlockMenuPage::CalloutFold => ("callout_fold", BlockMenuPage::Callout),
            _ => ("block_callout_style", BlockMenuPage::Actions),
        };
        let head = h_flex()
            .w_full()
            .h(px(26.0))
            .px_1()
            .items_center()
            .justify_between()
            .child(
                h_flex()
                    .id("callout-settings-back")
                    .px_1()
                    .py_0p5()
                    .gap_0p5()
                    .items_center()
                    .rounded(radius)
                    .cursor_pointer()
                    .text_xs()
                    .text_color(muted)
                    .hover(move |d| d.bg(hover).text_color(fg))
                    .child(icon(IconName::ChevronLeft).size(px(13.0)))
                    .child(tr("block_menu_back"))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.overlays.block_menu_page = back;
                        cx.notify();
                    })),
            )
            .child(
                div()
                    .px_1()
                    .text_xs()
                    .font_weight(gpui::FontWeight::MEDIUM)
                    .text_color(fg)
                    .truncate()
                    .child(tr(title)),
            );
        let content = v_flex()
            .child(head)
            .child(div().my_1().h(px(1.0)).bg(border));
        match page {
            BlockMenuPage::CalloutType => {
                content
                    .children(BUILTIN_TYPES.iter().enumerate().map(
                        |(idx, &(kind, shade, emoji))| {
                            let selected = header.kind.eq_ignore_ascii_case(kind);
                            let accent = crate::editor::callout_colors(shade, dark).0;
                            h_flex()
                                .id(("callout-type", idx))
                                .w_full()
                                .h(px(28.0))
                                .px_2()
                                .gap_2()
                                .items_center()
                                .rounded(radius)
                                .cursor_pointer()
                                .text_sm()
                                .hover(move |d| d.bg(hover))
                                .child(
                                    div()
                                        .w(px(18.0))
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .text_sm()
                                        .child(emoji),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w(px(0.0))
                                        .truncate()
                                        .child(callout_kind_label(kind)),
                                )
                                .when(selected, |row| {
                                    row.child(
                                        icon(IconName::Check).size(px(14.0)).text_color(accent),
                                    )
                                })
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.overlays.block_menu_page = BlockMenuPage::Callout;
                                    this.apply_callout_settings(
                                        start,
                                        CalloutUpdate {
                                            kind: Some(kind.to_owned()),
                                            ..Default::default()
                                        },
                                        cx,
                                    );
                                }))
                        },
                    ))
                    .into_any_element()
            }
            BlockMenuPage::CalloutFold => content
                .children(
                    [
                        CalloutFold::None,
                        CalloutFold::Expanded,
                        CalloutFold::Collapsed,
                    ]
                    .into_iter()
                    .enumerate()
                    .map(|(idx, fold)| {
                        block_menu_row(
                            ("callout-fold", idx),
                            IconName::ChevronsUpDown,
                            tr(callout_fold_label(fold)),
                            cx,
                        )
                        .when(header.fold == fold, |row| {
                            row.child(icon(IconName::Check).size(px(14.0)))
                        })
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.overlays.block_menu_page = BlockMenuPage::Callout;
                            this.apply_callout_settings(
                                start,
                                CalloutUpdate {
                                    fold: Some(fold),
                                    ..Default::default()
                                },
                                cx,
                            );
                        }))
                    }),
                )
                .into_any_element(),
            _ => {
                let default_shade = diana_core::callout::default_color(&header.kind);
                let default_accent = crate::editor::callout_colors(default_shade, dark).0;
                let default_selected = header.color.is_none();
                let default_pill = h_flex()
                    .id("callout-color-default")
                    .h(px(20.0))
                    .px_1p5()
                    .gap_1()
                    .items_center()
                    .rounded_full()
                    .cursor_pointer()
                    .text_xs()
                    .bg(if default_selected {
                        default_accent.opacity(0.14)
                    } else {
                        gpui::transparent_black()
                    })
                    .text_color(if default_selected {
                        default_accent
                    } else {
                        muted
                    })
                    .hover(move |d| {
                        if default_selected {
                            d.bg(default_accent.opacity(0.2))
                        } else {
                            d.bg(hover).text_color(fg)
                        }
                    })
                    .child(tr("callout_default"))
                    .when(default_selected, |row| {
                        row.child(
                            icon(IconName::Check)
                                .size(px(11.0))
                                .text_color(default_accent),
                        )
                    })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.apply_callout_settings(
                            start,
                            CalloutUpdate {
                                color: Some(None),
                                ..Default::default()
                            },
                            cx,
                        );
                    }));
                let swatches = CalloutColor::ALL
                    .into_iter()
                    .enumerate()
                    .map(|(idx, color)| {
                        let accent = crate::editor::callout_colors(color, dark).0;
                        let selected = header.color == Some(color);
                        div()
                            .id(("callout-color", idx))
                            .p(px(1.5))
                            .rounded_full()
                            .border_1()
                            .border_color(if selected {
                                accent
                            } else {
                                gpui::transparent_black()
                            })
                            .cursor_pointer()
                            .hover(move |d| d.border_color(accent.opacity(0.65)))
                            .child(
                                h_flex()
                                    .size(px(18.0))
                                    .items_center()
                                    .justify_center()
                                    .rounded_full()
                                    .bg(accent)
                                    .when(selected, |dot| {
                                        dot.child(
                                            icon(IconName::Check)
                                                .size(px(11.0))
                                                .text_color(gpui::white()),
                                        )
                                    }),
                            )
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.apply_callout_settings(
                                    start,
                                    CalloutUpdate {
                                        color: Some(Some(color)),
                                        ..Default::default()
                                    },
                                    cx,
                                );
                            }))
                    })
                    .collect::<Vec<_>>();
                let type_row =
                    block_menu_row("callout-type-menu", IconName::Info, tr("callout_type"), cx)
                        .child(
                            div()
                                .text_xs()
                                .text_color(muted)
                                .truncate()
                                .max_w(px(108.0))
                                .child(callout_kind_label(&header.kind)),
                        )
                        .child(
                            icon(IconName::ChevronRight)
                                .size(px(14.0))
                                .text_color(muted),
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.overlays.block_menu_page = BlockMenuPage::CalloutType;
                            cx.notify();
                        }));
                let fold_row = block_menu_row(
                    "callout-fold-menu",
                    IconName::ChevronsUpDown,
                    tr("callout_fold"),
                    cx,
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(muted)
                        .truncate()
                        .max_w(px(131.0))
                        .child(tr(callout_fold_label(header.fold))),
                )
                .child(
                    icon(IconName::ChevronRight)
                        .size(px(14.0))
                        .text_color(muted),
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    this.overlays.block_menu_page = BlockMenuPage::CalloutFold;
                    cx.notify();
                }));
                let emoji_row = block_menu_row(
                    "callout-change-icon",
                    IconName::Sticker,
                    tr("callout_change_icon"),
                    cx,
                )
                .child(
                    div()
                        .size(px(22.0))
                        .rounded(radius)
                        .bg(muted_bg)
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_xs()
                        .child(header.effective_icon().to_owned()),
                )
                .child(
                    icon(IconName::ChevronRight)
                        .size(px(14.0))
                        .text_color(muted),
                )
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.overlays.block_menu = None;
                    this.open_emoji_picker_at(
                        PickerTarget::CalloutIcon(start),
                        Some(at),
                        window,
                        cx,
                    );
                }));
                content
                    .child(type_row)
                    .child(fold_row)
                    .child(div().my_1().h(px(1.0)).bg(border))
                    .child(
                        v_flex()
                            .px_2()
                            .py_1()
                            .gap_1p5()
                            .child(
                                h_flex()
                                    .w_full()
                                    .items_center()
                                    .justify_between()
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(muted)
                                            .child(tr("callout_color")),
                                    )
                                    .child(default_pill),
                            )
                            .child(
                                h_flex()
                                    .w_full()
                                    .items_center()
                                    .justify_between()
                                    .children(swatches),
                            ),
                    )
                    .child(div().my_1().h(px(1.0)).bg(border))
                    .child(emoji_row)
                    .when(header.icon.is_some(), |content| {
                        content.child(
                            block_menu_row(
                                "callout-reset-icon",
                                IconName::RotateCcw,
                                tr("callout_reset_icon"),
                                cx,
                            )
                            .on_click(cx.listener(
                                move |this, _, _, cx| {
                                    this.apply_callout_settings(
                                        start,
                                        CalloutUpdate {
                                            icon: Some(None),
                                            ..Default::default()
                                        },
                                        cx,
                                    );
                                },
                            )),
                        )
                    })
                    .into_any_element()
            }
        }
    }
}
