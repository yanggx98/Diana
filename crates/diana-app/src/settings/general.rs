use super::*;

impl SettingsView {
    pub(super) fn render_general(
        &mut self,
        mut content: gpui::Stateful<gpui::Div>,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let dark = cx.theme().is_dark();
        let danger = cx.theme().danger;
        let language_control =
            Self::segmented_box(cx).children(Language::ALL.into_iter().map(|language| {
                Button::new(format!("language-{}", language.code()))
                    .ghost()
                    .xsmall()
                    .label(language.label())
                    .selected(i18n::selected(cx) == language)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.language_error = i18n::select(language, cx)
                            .err()
                            .map(|error| error.to_string());
                        cx.notify();
                    }))
            }));

        let mode_button = |id: &'static str, label: &'static str, mode: ThemeMode| {
            Button::new(id)
                .ghost()
                .xsmall()
                .label(label)
                .selected((mode == ThemeMode::Dark) == dark)
                .on_click(move |_, window, cx| {
                    Theme::change(mode, Some(window), cx);
                })
        };

        let theme_control = Self::segmented_box(cx)
            .child(mode_button("theme-light", tr("light"), ThemeMode::Light))
            .child(mode_button("theme-dark", tr("dark"), ThemeMode::Dark));
        content = content
            .child(Self::section(
                None,
                vec![
                    Self::row(
                        tr("interface_language"),
                        tr("language_hint"),
                        language_control,
                        cx,
                    )
                    .into_any_element(),
                    Self::row(tr("theme"), tr("theme_hint"), theme_control, cx).into_any_element(),
                ],
                cx,
            ))
            .children(self.language_error.as_ref().map(|error| {
                div()
                    .text_xs()
                    .text_color(danger)
                    .child(message("save_settings_failed", &[("error", error)]))
            }))
            .child(Self::section(
                Some(tr("card_data_title")),
                vec![Self::card_data_row(cx).into_any_element()],
                cx,
            ));
        content
    }

    fn card_data_row(cx: &App) -> impl IntoElement {
        let fetch_on = card_fetch_enabled(cx);
        let controls = h_flex()
            .items_center()
            .gap_2()
            .flex_none()
            .child(
                Button::new("card-fetch-toggle")
                    .outline()
                    .xsmall()
                    .selected(fetch_on)
                    .label(if fetch_on {
                        tr("card_fetch_on")
                    } else {
                        tr("card_fetch_off")
                    })
                    .on_click(move |_, _, cx| set_card_fetch_enabled(!fetch_on, cx)),
            )
            .child(
                Button::new("card-clear-cache")
                    .ghost()
                    .xsmall()
                    .label(tr("card_clear_cache"))
                    .on_click(|_, _, cx| clear_active_card_cache(cx)),
            );
        Self::row(tr("card_fetch_label"), tr("card_fetch_hint"), controls, cx)
    }
}
