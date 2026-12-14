use super::*;

impl SettingsView {
    pub(super) fn render_rendering(
        &mut self,
        mut content: gpui::Stateful<gpui::Div>,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let dark = cx.theme().is_dark();
        let lh = line_height(cx);
        let typo = editor_typography(cx);
        let list_spacing_control = Self::stepper(
            "list-spacing-less",
            "list-spacing-more",
            format!("{}px", typo.rhythm.list_item_spacing.round() as i32),
            |cx| {
                set_list_item_spacing(
                    typography(cx).list_item_spacing - LIST_ITEM_SPACING_STEP,
                    cx,
                )
            },
            |cx| {
                set_list_item_spacing(
                    typography(cx).list_item_spacing + LIST_ITEM_SPACING_STEP,
                    cx,
                )
            },
            cx,
        );
        content = content
            .child(Self::section(
                Some(tr("list_style")),
                vec![
                    list_style_previews(typo.rhythm, cx).into_any_element(),
                    Self::row(
                        tr("list_item_spacing"),
                        tr("list_item_spacing_hint"),
                        list_spacing_control,
                        cx,
                    )
                    .into_any_element(),
                ],
                cx,
            ))
            .child(Self::section(
                None,
                vec![Self::highlight_row(dark, lh, cx).into_any_element()],
                cx,
            ))
            .child(Self::section(
                None,
                vec![Self::link_card_row(cx).into_any_element()],
                cx,
            ));
        content
    }

    fn highlight_row(dark: bool, lh: f32, cx: &App) -> impl IntoElement {
        let t = cx.theme();
        let active_style = highlight_style(cx);
        let active_color = highlight_color(cx);

        let color_dots = h_flex().items_center().gap_1().flex_none().children(
            HighlightColor::ALL.iter().copied().map(|color| {
                let label = tr(match color {
                    HighlightColor::Mint => "hl_color_mint",
                    HighlightColor::Teal => "hl_color_teal",
                    HighlightColor::Rose => "hl_color_rose",
                    HighlightColor::Lavender => "hl_color_lavender",
                    HighlightColor::Sky => "hl_color_sky",
                    HighlightColor::Warm => "hl_color_warm",
                    HighlightColor::Peach => "hl_color_peach",
                });
                let swatch = color.swatch();
                let ring = if active_color == color {
                    swatch
                } else {
                    gpui::hsla(0.0, 0.0, 0.0, 0.0)
                };
                Button::new(format!("hl-color-{}", color.id()))
                    .ghost()
                    .xsmall()
                    .rounded_full()
                    .w(px(22.0))
                    .h(px(22.0))
                    .p_0()
                    .tooltip(label)
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_center()
                            .size(px(20.0))
                            .rounded_full()
                            .border_2()
                            .border_color(ring)
                            .child(div().size(px(12.0)).rounded_full().bg(swatch)),
                    )
                    .on_click(move |_, _, cx| set_highlight_color(color, cx))
            }),
        );

        let preview = div()
            .px_3p5()
            .py_2p5()
            .rounded(t.radius)
            .border_1()
            .border_color(t.border)
            .bg(t.background)
            .text_sm()
            .text_color(t.foreground)
            .child(HighlightPreview::new(
                tr("highlight_preview_sample"),
                active_style,
                active_color,
                dark,
                lh,
            ));

        let style_buttons =
            div()
                .flex()
                .flex_wrap()
                .gap_1()
                .children(HighlightStyle::ALL.iter().copied().map(|style| {
                    let label = tr(match style {
                        HighlightStyle::Flat => "hl_style_flat",
                        HighlightStyle::Pill => "hl_style_pill",
                        HighlightStyle::HalfStroke => "hl_style_half_stroke",
                        HighlightStyle::TintUnderline => "hl_style_tint_underline",
                        HighlightStyle::Underline => "hl_style_underline",
                        HighlightStyle::Wavy => "hl_style_wavy",
                        HighlightStyle::Badge => "hl_style_badge",
                        HighlightStyle::DualStroke => "hl_style_dual_stroke",
                        HighlightStyle::SketchBrush => "hl_style_sketch_brush",
                        HighlightStyle::SketchDouble => "hl_style_sketch_double",
                        HighlightStyle::SketchCircle => "hl_style_sketch_circle",
                    });
                    Button::new(format!("hl-style-{}", style.id()))
                        .ghost()
                        .xsmall()
                        .label(label)
                        .selected(active_style == style)
                        .on_click(move |_, _, cx| set_highlight_style(style, cx))
                }));

        v_flex()
            .gap_3()
            .py_3()
            .child(
                h_flex()
                    .items_center()
                    .justify_between()
                    .gap_3()
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w(px(0.0))
                            .gap_0p5()
                            .child(div().text_sm().font_medium().child(tr("highlight")))
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(t.muted_foreground)
                                    .child(tr("highlight_hint")),
                            ),
                    )
                    .child(color_dots),
            )
            .child(preview)
            .child(style_buttons)
    }

    fn link_card_row(cx: &App) -> impl IntoElement {
        let t = cx.theme();
        let active_style = card_style(cx);

        let style_buttons = div().flex().flex_wrap().gap_1().children(
            diana_core::card::CardStyle::ALL
                .iter()
                .copied()
                .map(|style| {
                    let label = tr(match style {
                        diana_core::card::CardStyle::Classic => "card_style_classic",
                        diana_core::card::CardStyle::Compact => "card_style_compact",
                        diana_core::card::CardStyle::Banner => "card_style_banner",
                        diana_core::card::CardStyle::Media => "card_style_media",
                        diana_core::card::CardStyle::Minimal => "card_style_minimal",
                    });
                    Button::new(format!("card-style-{}", style.id()))
                        .ghost()
                        .xsmall()
                        .label(label)
                        .selected(active_style == style)
                        .on_click(move |_, _, cx| set_card_style(style, cx))
                }),
        );

        v_flex()
            .gap_3()
            .py_3()
            .child(
                v_flex()
                    .gap_0p5()
                    .child(div().text_sm().font_medium().child(tr("card_style_title")))
                    .child(
                        div()
                            .text_xs()
                            .text_color(t.muted_foreground)
                            .child(tr("card_style_hint")),
                    ),
            )
            .child(style_buttons)
            .child(crate::editor::link_card_preview(
                active_style,
                tr("card_preview_title"),
                tr("card_preview_description"),
                editor_code_font(cx),
                crate::workspace::editor_palette(cx),
            ))
    }
}
