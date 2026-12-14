use super::*;

impl SettingsView {
    fn toggle_font_picker(
        &mut self,
        target: FontPickerTarget,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.font_picker == Some(target) {
            self.font_picker = None;
        } else {
            self.font_picker = Some(target);
            self.font_query.clear();
            self.font_search.update(cx, |state, cx| {
                state.set_value("", window, cx);
                state.focus(window, cx);
            });
            self.font_scroll.scroll_to_item(0, ScrollStrategy::Top);
        }
        cx.notify();
    }

    fn font_slot_row(
        &self,
        id_prefix: &'static str,
        label: &'static str,
        target: FontPickerTarget,
        current: Option<SharedString>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let t = cx.theme();
        let border = t.border;
        let muted = t.muted_foreground;
        let danger = t.danger;
        let radius = t.radius;
        let is_open = self.font_picker == Some(target);
        let missing = current
            .as_deref()
            .is_some_and(|name| !font_is_available(name, cx));
        let display = match &current {
            Some(name) => name.clone(),
            None => SharedString::from(tr(target.default_label_key())),
        };
        let has_value = current.is_some();

        v_flex()
            .gap_1()
            .child(
                h_flex()
                    .items_center()
                    .justify_between()
                    .gap_3()
                    .child(div().text_xs().text_color(muted).child(label))
                    .child(
                        h_flex()
                            .items_center()
                            .gap_1()
                            .child(
                                Button::new(format!("{id_prefix}-pick"))
                                    .ghost()
                                    .xsmall()
                                    .selected(is_open)
                                    .border_1()
                                    .border_color(if missing {
                                        danger.opacity(0.6)
                                    } else {
                                        border.opacity(0.8)
                                    })
                                    .rounded(radius)
                                    .max_w(px(230.0))
                                    .child(
                                        h_flex()
                                            .items_center()
                                            .gap_1p5()
                                            .child(
                                                div()
                                                    .truncate()
                                                    .max_w(px(190.0))
                                                    .text_xs()
                                                    .when(!has_value, |d| d.text_color(muted))
                                                    .child(display),
                                            )
                                            .child(
                                                Icon::new(if is_open {
                                                    IconName::ChevronUp
                                                } else {
                                                    IconName::ChevronDown
                                                })
                                                .size_3(),
                                            ),
                                    )
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.toggle_font_picker(target, window, cx);
                                    })),
                            )
                            .when(has_value, |d| {
                                d.child(
                                    Button::new(format!("{id_prefix}-clear"))
                                        .ghost()
                                        .xsmall()
                                        .icon(IconName::X)
                                        .tooltip(tr("font_reset"))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            target.apply(None, cx);
                                            if this.font_picker == Some(target) {
                                                this.font_picker = None;
                                            }
                                            cx.notify();
                                        })),
                                )
                            }),
                    ),
            )
            .when(missing, |d| {
                let name = current.as_deref().unwrap_or("");
                d.child(
                    div()
                        .text_xs()
                        .text_color(danger)
                        .child(message("font_not_installed", &[("font", &name)])),
                )
            })
            .when(is_open, |d| d.child(self.font_picker_panel(target, cx)))
    }

    fn font_picker_panel(
        &self,
        target: FontPickerTarget,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let t = cx.theme();
        let bg = t.popover;
        let border = t.border;
        let fg = t.foreground;
        let muted = t.muted_foreground;
        let hover = t.list_hover;
        let accent = t.primary;
        let radius = t.radius;

        let custom = custom_fonts(cx);
        let selected = target.current(&custom);
        let query = self.font_query.trim().to_lowercase();
        let all = installed_fonts(cx);

        // Item 0 (when search is empty) resets to default/auto; remaining items are matching fonts.
        let mut items: Vec<Option<SharedString>> = Vec::new();
        if query.is_empty() {
            items.push(None);
        }
        for name in all {
            if query.is_empty() || name.to_lowercase().contains(&query) {
                items.push(Some(name));
            }
        }
        let total = items.len();
        let items = Rc::new(items);
        let default_label = SharedString::from(tr(target.default_label_key()));

        v_flex()
            .mt_1()
            .p_2()
            .gap_2()
            .rounded(radius)
            .border_1()
            .border_color(border)
            .bg(bg)
            .child(Input::new(&self.font_search).xsmall().cleanable(true))
            .child(if total == 0 {
                div()
                    .py_4()
                    .text_xs()
                    .text_center()
                    .text_color(muted)
                    .child(tr("font_no_matches"))
                    .into_any_element()
            } else {
                uniform_list(
                    "font-picker-list",
                    total,
                    cx.processor(move |this, range: std::ops::Range<usize>, _, cx| {
                        let _ = this;
                        range
                            .map(|ix| {
                                let entry = items[ix].clone();
                                let is_selected = match (&entry, &selected) {
                                    (None, None) => true,
                                    (Some(a), Some(b)) => a.eq_ignore_ascii_case(b),
                                    _ => false,
                                };
                                let label = entry.clone().unwrap_or_else(|| default_label.clone());
                                let preview_family = entry.clone();
                                h_flex()
                                    .id(("font-opt", ix))
                                    .h(px(28.0))
                                    .px_2()
                                    .items_center()
                                    .justify_between()
                                    .gap_2()
                                    .rounded(radius)
                                    .cursor_pointer()
                                    .hover(move |d| d.bg(hover))
                                    .child(
                                        div()
                                            .truncate()
                                            .text_sm()
                                            .text_color(if entry.is_none() { muted } else { fg })
                                            .when_some(preview_family, |d, fam| d.font_family(fam))
                                            .child(label),
                                    )
                                    .when(is_selected, |d| {
                                        d.child(
                                            Icon::new(IconName::Check)
                                                .size_3p5()
                                                .text_color(accent),
                                        )
                                    })
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        target.apply(entry.as_ref().map(|s| s.to_string()), cx);
                                        this.font_picker = None;
                                        cx.notify();
                                    }))
                            })
                            .collect()
                    }),
                )
                .h(px(200.0))
                .track_scroll(&self.font_scroll)
                .into_any_element()
            })
    }

    pub(super) fn body_font_section_row(
        &self,
        active_font: EditorFont,
        font_control: impl IntoElement,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let t = cx.theme();
        let border = t.border;
        let bg = t.muted.opacity(0.28);
        let radius = t.radius;
        let muted = t.muted_foreground;
        let custom = custom_fonts(cx);
        let preview_font = editor_body_font(cx);

        v_flex()
            .py_3()
            .gap_2p5()
            .child(
                h_flex()
                    .items_center()
                    .justify_between()
                    .gap_4()
                    .child(
                        v_flex()
                            .min_w(px(0.0))
                            .gap_0p5()
                            .child(div().text_sm().font_medium().child(tr("font_family")))
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(muted)
                                    .child(tr("font_family_hint")),
                            ),
                    )
                    .child(font_control),
            )
            .when(active_font == EditorFont::Custom, |d| {
                d.child(
                    v_flex()
                        .pl_3()
                        .border_l_2()
                        .border_color(border.opacity(0.8))
                        .gap_2()
                        .child(self.font_slot_row(
                            "body-primary",
                            tr("font_primary"),
                            FontPickerTarget::BodyPrimary,
                            custom.body_primary.clone(),
                            cx,
                        ))
                        .child(self.font_slot_row(
                            "body-fallback",
                            tr("font_fallback"),
                            FontPickerTarget::BodyFallback,
                            custom.body_fallback.clone(),
                            cx,
                        ))
                        .child(
                            div()
                                .px_3()
                                .py_2()
                                .rounded(radius)
                                .bg(bg)
                                .border_1()
                                .border_color(border.opacity(0.6))
                                .text_sm()
                                .when_some(preview_font, |d, f| d.font(f))
                                .child(
                                    h_flex()
                                        .flex_wrap()
                                        .gap_2()
                                        .child(tr("font_preview_sample"))
                                        .child(div().font_bold().child(tr("font_preview_bold")))
                                        .child(div().italic().child(tr("font_preview_italic"))),
                                ),
                        ),
                )
            })
    }

    pub(super) fn code_font_section_row(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let t = cx.theme();
        let border = t.border;
        let bg = t.muted.opacity(0.28);
        let radius = t.radius;
        let muted = t.muted_foreground;
        let custom = custom_fonts(cx);
        let preview_font = editor_code_font(cx);

        v_flex()
            .py_3()
            .gap_2p5()
            .child(
                v_flex()
                    .min_w(px(0.0))
                    .gap_0p5()
                    .child(div().text_sm().font_medium().child(tr("code_font_family")))
                    .child(
                        div()
                            .text_xs()
                            .text_color(muted)
                            .child(tr("code_font_family_hint")),
                    ),
            )
            .child(
                v_flex()
                    .pl_3()
                    .border_l_2()
                    .border_color(border.opacity(0.8))
                    .gap_2()
                    .child(self.font_slot_row(
                        "code-primary",
                        tr("font_primary"),
                        FontPickerTarget::CodePrimary,
                        custom.code_primary.clone(),
                        cx,
                    ))
                    .child(self.font_slot_row(
                        "code-fallback",
                        tr("font_fallback"),
                        FontPickerTarget::CodeFallback,
                        custom.code_fallback.clone(),
                        cx,
                    ))
                    .child(
                        div()
                            .px_3()
                            .py_2()
                            .rounded(radius)
                            .bg(bg)
                            .border_1()
                            .border_color(border.opacity(0.6))
                            .text_xs()
                            .font(preview_font)
                            .child(tr("code_font_preview_sample")),
                    ),
            )
    }
}
