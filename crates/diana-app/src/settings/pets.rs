use super::*;

impl SettingsView {
    pub(super) fn render_pets(
        &mut self,
        mut content: gpui::Stateful<gpui::Div>,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let dark = cx.theme().is_dark();
        let pet_settings = crate::pet::settings(cx);
        let show_pet_switch = Switch::new("show-pet")
            .checked(pet_settings.enabled)
            .accessibility_label(tr("show_pet"))
            .on_click(|checked, _, cx| {
                set_show_pet(*checked, cx);
            });
        let pet_roam_switch = Switch::new("pet-roam-blocks")
            .checked(pet_settings.roam_blocks)
            .accessibility_label(tr("pet_roam_blocks"))
            .on_click(|checked, _, cx| {
                set_pet_roam_blocks(*checked, cx);
            });
        let pet_roster_control = Self::segmented_box(cx).children(
            diana_core::pet::PetSpecies::ALL.into_iter().map(|species| {
                let label = tr(match species {
                    diana_core::pet::PetSpecies::Gemini => "pet_gemini",
                    diana_core::pet::PetSpecies::Claude => "pet_claude",
                    diana_core::pet::PetSpecies::Whale => "pet_whale",
                    diana_core::pet::PetSpecies::Gpt => "pet_gpt",
                    diana_core::pet::PetSpecies::Roxy => "pet_roxy",
                    diana_core::pet::PetSpecies::Eris => "pet_eris",
                    diana_core::pet::PetSpecies::Sylphy => "pet_sylphy",
                });
                let active = pet_settings.species.contains(&species);
                Button::new(format!("pet-species-{}", species.id()))
                    .ghost()
                    .xsmall()
                    .label(label)
                    .selected(active)
                    .on_click(move |_, _, cx| toggle_pet_species(species, cx))
            }),
        );
        let pet_style_control = Self::segmented_box(cx).children(
            diana_core::pet::PetStyle::ALL.into_iter().map(|style| {
                let label = tr(match style {
                    diana_core::pet::PetStyle::Mascot => "pet_style_mascot",
                    diana_core::pet::PetStyle::Chibi => "pet_style_chibi",
                });
                Button::new(format!("pet-style-{}", style.id()))
                    .ghost()
                    .xsmall()
                    .label(label)
                    .selected(pet_settings.style == style)
                    .on_click(move |_, _, cx| set_pet_style(style, cx))
            }),
        );
        let pet_prop_control = Self::segmented_box(cx).children(
            diana_core::pet::HabitatPropMode::ALL
                .into_iter()
                .map(|mode| {
                    let label = tr(match mode {
                        diana_core::pet::HabitatPropMode::Auto => "pet_prop_auto",
                        diana_core::pet::HabitatPropMode::Off => "pet_prop_off",
                        diana_core::pet::HabitatPropMode::Coffee => "pet_prop_coffee",
                        diana_core::pet::HabitatPropMode::Books => "pet_prop_books",
                        diana_core::pet::HabitatPropMode::Plant => "pet_prop_plant",
                        diana_core::pet::HabitatPropMode::Lamp => "pet_prop_lamp",
                    });
                    Button::new(format!("pet-prop-{}", mode.id()))
                        .ghost()
                        .xsmall()
                        .label(label)
                        .selected(pet_settings.prop_mode == mode)
                        .on_click(move |_, _, cx| set_pet_prop_mode(mode, cx))
                }),
        );
        let t = cx.theme();
        let preview_style = pet_settings.style;
        let preview_scale = 3.0_f32;
        let sprite_w = diana_core::pet::PET_GRID_W as f32 * preview_scale;
        let sprite_h = preview_style.grid_height() as f32 * preview_scale;
        let preview_cards = h_flex().flex_wrap().gap_2().children(
            diana_core::pet::PetSpecies::ALL.into_iter().map(|species| {
                let active = pet_settings.enabled && pet_settings.species.contains(&species);
                let label = tr(match species {
                    diana_core::pet::PetSpecies::Gemini => "pet_gemini",
                    diana_core::pet::PetSpecies::Claude => "pet_claude",
                    diana_core::pet::PetSpecies::Whale => "pet_whale",
                    diana_core::pet::PetSpecies::Gpt => "pet_gpt",
                    diana_core::pet::PetSpecies::Roxy => "pet_roxy",
                    diana_core::pet::PetSpecies::Eris => "pet_eris",
                    diana_core::pet::PetSpecies::Sylphy => "pet_sylphy",
                });
                v_flex()
                    .id(format!("pet-preview-card-{}", species.id()))
                    .flex_1()
                    .min_w(px(86.0))
                    .items_center()
                    .gap_1p5()
                    .py_3()
                    .px_2()
                    .rounded(t.radius)
                    .border_1()
                    .border_color(if active { t.primary } else { t.border })
                    .bg(if active { t.secondary } else { t.background })
                    .when(!active, |d| d.opacity(0.45))
                    .cursor_pointer()
                    .on_click(move |_, _, cx| toggle_pet_species(species, cx))
                    .child(
                        div()
                            .w(px(sprite_w))
                            .h(px(48.0))
                            .flex()
                            .items_end()
                            .justify_center()
                            .child(
                                gpui::canvas(
                                    |bounds, _, _| bounds,
                                    move |bounds, _, window, _| {
                                        crate::pet::paint_preview(
                                            species,
                                            preview_style,
                                            dark,
                                            preview_scale,
                                            bounds.origin,
                                            window,
                                        );
                                    },
                                )
                                .w(px(sprite_w))
                                .h(px(sprite_h)),
                            ),
                    )
                    .child(
                        div()
                            .text_xs()
                            .font_medium()
                            .text_color(if active {
                                t.foreground
                            } else {
                                t.muted_foreground
                            })
                            .child(label),
                    )
            }),
        );

        let preview_row = v_flex()
            .gap_2()
            .px_4()
            .py_3()
            .child(preview_cards)
            .child(
                div()
                    .text_xs()
                    .text_color(t.muted_foreground)
                    .child(tr("pet_preview_hint")),
            )
            .into_any_element();

        let mut main_rows = vec![
            preview_row,
            Self::row(tr("show_pet"), tr("show_pet_hint"), show_pet_switch, cx).into_any_element(),
        ];
        if pet_settings.enabled {
            main_rows.push(
                Self::row(tr("pet_style"), tr("pet_style_hint"), pet_style_control, cx)
                    .into_any_element(),
            );
            main_rows.push(
                Self::row(
                    tr("pet_roam_blocks"),
                    tr("pet_roam_blocks_hint"),
                    pet_roam_switch,
                    cx,
                )
                .into_any_element(),
            );
        }
        content = content.child(Self::section(None, main_rows, cx));
        if pet_settings.enabled {
            content = content.child(Self::section(
                Some(tr("pet_section_companions")),
                vec![
                    Self::row(
                        tr("pet_roster"),
                        tr("pet_roster_hint"),
                        pet_roster_control,
                        cx,
                    )
                    .into_any_element(),
                    Self::row(tr("pet_prop"), tr("pet_prop_hint"), pet_prop_control, cx)
                        .into_any_element(),
                ],
                cx,
            ));
        }
        content
    }
}
