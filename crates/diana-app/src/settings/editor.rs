use super::*;

impl SettingsView {
    pub(super) fn render_editor(
        &mut self,
        mut content: gpui::Stateful<gpui::Div>,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let blink = cx.try_global::<CaretBlink>().is_none_or(|b| b.0);
        let smooth_caret = cx.try_global::<SmoothCaret>().is_none_or(|s| s.0);
        let auto_space = cx.try_global::<AutoSpace>().is_none_or(|a| a.0);

        let smart_delete = cx.try_global::<SmartDelete>().is_none_or(|a| a.0);
        let quick_insert = quick_insert_config(cx);
        let typewriter_mode = cx.try_global::<TypewriterMode>().is_some_and(|t| t.0);
        let typewriter_dim = cx
            .try_global::<TypewriterDim>()
            .copied()
            .unwrap_or_default();
        let outline_scroll = cx
            .try_global::<OutlineScroll>()
            .map_or_else(OutlineScrollStyle::default, |s| s.0);
        let blink_control = Switch::new("caret-blink")
            .checked(blink)
            .accessibility_label(tr("cursor_blink"))
            .on_click(|checked, _, cx| {
                cx.set_global(CaretBlink(*checked));
                cx.refresh_windows();
            });

        let smooth_caret_control = Switch::new("smooth-caret")
            .checked(smooth_caret)
            .accessibility_label(tr("smooth_caret"))
            .on_click(|checked, _, cx| {
                set_smooth_caret(*checked, cx);
            });

        let auto_space_control = Switch::new("auto-space")
            .checked(auto_space)
            .accessibility_label(tr("auto_space"))
            .on_click(|checked, _, cx| {
                set_auto_space(*checked, cx);
            });

        let smart_delete_control = Switch::new("smart-delete")
            .checked(smart_delete)
            .accessibility_label(tr("smart_delete"))
            .on_click(|checked, _, cx| {
                set_smart_delete(*checked, cx);
            });

        let quick_insert_control = Switch::new("quick-insert")
            .checked(quick_insert.enabled)
            .accessibility_label(tr("quick_insert"))
            .on_click(|checked, _, cx| {
                set_quick_insert_enabled(*checked, cx);
            });

        let quick_insert_date_control = Self::segmented_box(cx).children(
            diana_core::quick_insert::DateFormat::ALL
                .iter()
                .copied()
                .map(|format| {
                    let label = match format {
                        diana_core::quick_insert::DateFormat::Iso => "2026-12-25",
                        diana_core::quick_insert::DateFormat::Slash => "2026/12/25",
                        diana_core::quick_insert::DateFormat::Dot => "2026.12.25",
                        diana_core::quick_insert::DateFormat::Cjk => "2026年12月25日",
                    };
                    Button::new(format!("quick-insert-date-{}", format.id()))
                        .ghost()
                        .xsmall()
                        .label(label)
                        .selected(quick_insert.date_format == format)
                        .on_click(move |_, _, cx| set_quick_insert_date_format(format, cx))
                }),
        );

        let quick_insert_time_control = Self::segmented_box(cx).children(
            diana_core::quick_insert::TimeFormat::ALL
                .iter()
                .copied()
                .map(|format| {
                    let label = match format {
                        diana_core::quick_insert::TimeFormat::Hm => "13:48",
                        diana_core::quick_insert::TimeFormat::Hms => "13:48:25",
                    };
                    Button::new(format!("quick-insert-time-{}", format.id()))
                        .ghost()
                        .xsmall()
                        .label(label)
                        .selected(quick_insert.time_format == format)
                        .on_click(move |_, _, cx| set_quick_insert_time_format(format, cx))
                }),
        );

        let typewriter_mode_control = Switch::new("typewriter-mode")
            .checked(typewriter_mode)
            .accessibility_label(tr("typewriter_mode"))
            .on_click(|checked, _, cx| {
                set_typewriter_mode(*checked, cx);
            });

        let typewriter_dim_control = Switch::new("typewriter-dim")
            .checked(typewriter_dim.enabled)
            .accessibility_label(tr("typewriter_dim"))
            .on_click(|checked, _, cx| {
                set_typewriter_dim(*checked, cx);
            });

        let typewriter_dim_divider_control = Switch::new("typewriter-dim-divider")
            .checked(typewriter_dim.divider)
            .accessibility_label(tr("typewriter_dim_divider"))
            .on_click(|checked, _, cx| {
                set_typewriter_dim_divider(*checked, cx);
            });

        let outline_scroll_control =
            Self::segmented_box(cx).children(OutlineScrollStyle::ALL.into_iter().map(|style| {
                let label = tr(match style {
                    OutlineScrollStyle::Smart => "outline_scroll_smart",
                    OutlineScrollStyle::Full => "outline_scroll_full",
                    OutlineScrollStyle::Instant => "outline_scroll_instant",
                });
                Button::new(format!("outline-scroll-{}", style.id()))
                    .ghost()
                    .xsmall()
                    .label(label)
                    .selected(outline_scroll == style)
                    .on_click(move |_, _, cx| {
                        set_outline_scroll(style, cx);
                    })
            }));

        let typing_sound = sound::settings(cx);
        let typing_sound_switch = Switch::new("typing-sound")
            .checked(typing_sound.enabled)
            .accessibility_label(tr("typing_sound"))
            .on_click(|checked, _, cx| {
                set_typing_sound_enabled(*checked, cx);
            });
        let typing_sound_profile_control =
            Self::segmented_box(cx).children(SoundProfile::ALL.iter().copied().map(|profile| {
                let label = tr(match profile {
                    SoundProfile::SnowThock => "typing_sound_snow_thock",
                    SoundProfile::SnowCrisp => "typing_sound_snow_crisp",
                });
                Button::new(format!("typing-sound-profile-{}", profile.id()))
                    .ghost()
                    .xsmall()
                    .label(label)
                    .selected(typing_sound.profile == profile)
                    .on_click(move |_, _, cx| set_typing_sound_profile(profile, cx))
            }));

        let speed = scroll_speed(cx);
        let lh = line_height(cx);
        let typo = editor_typography(cx);

        let font_control =
            Self::segmented_box(cx).children(EditorFont::ALL.iter().copied().map(|font| {
                let label = tr(match font {
                    EditorFont::Sans => "font_sans",
                    EditorFont::Serif => "font_serif",
                    EditorFont::Mono => "font_mono",
                    EditorFont::Custom => "font_custom",
                });
                Button::new(format!("editor-font-{}", font.id()))
                    .ghost()
                    .xsmall()
                    .label(label)
                    .selected(typo.font == font)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        set_editor_font(font, cx);
                        if font != EditorFont::Custom
                            && matches!(
                                this.font_picker,
                                Some(
                                    FontPickerTarget::BodyPrimary | FontPickerTarget::BodyFallback
                                )
                            )
                        {
                            this.font_picker = None;
                        }
                        cx.notify();
                    }))
            }));

        let width_control =
            Self::segmented_box(cx).children(EditorWidth::ALL.iter().copied().map(|width| {
                let label = tr(match width {
                    EditorWidth::Narrow => "width_narrow",
                    EditorWidth::Normal => "width_normal",
                    EditorWidth::Wide => "width_wide",
                    EditorWidth::Full => "width_full",
                });
                Button::new(format!("editor-width-{}", width.id()))
                    .ghost()
                    .xsmall()
                    .label(label)
                    .selected(typo.width == width)
                    .on_click(move |_, _, cx| set_editor_width(width, cx))
            }));
        let speed_control = Self::stepper(
            "scroll-slower",
            "scroll-faster",
            format!("{}%", (speed * 100.0).round()),
            |cx| set_scroll_speed(scroll_speed(cx) - SCROLL_SPEED_STEP, cx),
            |cx| set_scroll_speed(scroll_speed(cx) + SCROLL_SPEED_STEP, cx),
            cx,
        );
        let typewriter_dim_opacity_control = Self::stepper(
            "typewriter-dim-less",
            "typewriter-dim-more",
            format!("{}%", (typewriter_dim.dim_opacity * 100.0).round()),
            |cx| {
                let cur = cx
                    .try_global::<TypewriterDim>()
                    .copied()
                    .unwrap_or_default()
                    .dim_opacity;
                set_typewriter_dim_opacity(cur - FOCUS_DIM_OPACITY_STEP, cx);
            },
            |cx| {
                let cur = cx
                    .try_global::<TypewriterDim>()
                    .copied()
                    .unwrap_or_default()
                    .dim_opacity;
                set_typewriter_dim_opacity(cur + FOCUS_DIM_OPACITY_STEP, cx);
            },
            cx,
        );
        let typewriter_dim_shade_control = Self::stepper(
            "typewriter-shade-less",
            "typewriter-shade-more",
            format!("{}%", (typewriter_dim.shade_opacity * 100.0).round()),
            |cx| {
                let cur = cx
                    .try_global::<TypewriterDim>()
                    .copied()
                    .unwrap_or_default()
                    .shade_opacity;
                set_typewriter_dim_shade(cur - FOCUS_SHADE_OPACITY_STEP, cx);
            },
            |cx| {
                let cur = cx
                    .try_global::<TypewriterDim>()
                    .copied()
                    .unwrap_or_default()
                    .shade_opacity;
                set_typewriter_dim_shade(cur + FOCUS_SHADE_OPACITY_STEP, cx);
            },
            cx,
        );
        let typing_sound_volume_control = h_flex()
            .gap_2()
            .items_center()
            .child(Self::stepper(
                "typing-sound-quieter",
                "typing-sound-louder",
                format!("{}%", (typing_sound.volume * 100.0).round()),
                |cx| set_typing_sound_volume(sound::settings(cx).volume - VOLUME_STEP, cx),
                |cx| set_typing_sound_volume(sound::settings(cx).volume + VOLUME_STEP, cx),
                cx,
            ))
            .child(
                Button::new("typing-sound-preview")
                    .ghost()
                    .xsmall()
                    .label(tr("typing_sound_preview"))
                    .on_click(|_, _, cx| {
                        let s = sound::settings(cx);
                        sound::play_preview_phrase(s.profile, s.volume);
                    }),
            );
        let font_size_control = Self::stepper(
            "font-size-smaller",
            "font-size-larger",
            format!("{}px", typo.font_size.round() as i32),
            |cx| set_font_size(font_size(cx) - FONT_SIZE_STEP, cx),
            |cx| set_font_size(font_size(cx) + FONT_SIZE_STEP, cx),
            cx,
        );
        let line_height_control = Self::stepper(
            "line-height-tighter",
            "line-height-looser",
            format!("{lh:.2}"),
            |cx| set_line_height(line_height(cx) - LINE_HEIGHT_STEP, cx),
            |cx| set_line_height(line_height(cx) + LINE_HEIGHT_STEP, cx),
            cx,
        );
        let para_spacing_control = Self::stepper(
            "para-spacing-less",
            "para-spacing-more",
            format!("{}px", typo.rhythm.paragraph_spacing.round() as i32),
            |cx| {
                set_paragraph_spacing(
                    typography(cx).paragraph_spacing - PARAGRAPH_SPACING_STEP,
                    cx,
                )
            },
            |cx| {
                set_paragraph_spacing(
                    typography(cx).paragraph_spacing + PARAGRAPH_SPACING_STEP,
                    cx,
                )
            },
            cx,
        );
        let block_margin_control = Self::stepper(
            "block-margin-less",
            "block-margin-more",
            format!("{}px", typo.rhythm.block_margin.round() as i32),
            |cx| set_block_margin(typography(cx).block_margin - BLOCK_MARGIN_STEP, cx),
            |cx| set_block_margin(typography(cx).block_margin + BLOCK_MARGIN_STEP, cx),
            cx,
        );
        let heading_spacing_control = Self::stepper(
            "heading-spacing-less",
            "heading-spacing-more",
            format!("{:.2}x", typo.rhythm.heading_spacing),
            |cx| set_heading_spacing(typography(cx).heading_spacing - HEADING_SPACING_STEP, cx),
            |cx| set_heading_spacing(typography(cx).heading_spacing + HEADING_SPACING_STEP, cx),
            cx,
        );
        let body_font_row = self
            .body_font_section_row(typo.font, font_control, cx)
            .into_any_element();
        let code_font_row = self.code_font_section_row(cx).into_any_element();
        content = content
            .child(Self::section(
                Some(tr("settings_typography")),
                vec![
                    body_font_row,
                    code_font_row,
                    Self::row(tr("font_size"), tr("font_size_hint"), font_size_control, cx)
                        .into_any_element(),
                    Self::row(
                        tr("editor_width"),
                        tr("editor_width_hint"),
                        width_control,
                        cx,
                    )
                    .into_any_element(),
                ],
                cx,
            ))
            .child(Self::section(
                Some(tr("settings_spacing")),
                vec![
                    Self::row(
                        tr("line_height"),
                        tr("line_height_hint"),
                        line_height_control,
                        cx,
                    )
                    .into_any_element(),
                    Self::row(
                        tr("paragraph_spacing"),
                        tr("paragraph_spacing_hint"),
                        para_spacing_control,
                        cx,
                    )
                    .into_any_element(),
                    Self::row(
                        tr("block_margin"),
                        tr("block_margin_hint"),
                        block_margin_control,
                        cx,
                    )
                    .into_any_element(),
                    Self::row(
                        tr("heading_spacing"),
                        tr("heading_spacing_hint"),
                        heading_spacing_control,
                        cx,
                    )
                    .into_any_element(),
                ],
                cx,
            ))
            .child(Self::section(
                Some(tr("settings_interaction")),
                {
                    let mut rows = vec![
                        Self::row(
                            tr("cursor_blink"),
                            tr("cursor_blink_hint"),
                            blink_control,
                            cx,
                        )
                        .into_any_element(),
                        Self::row(
                            tr("smooth_caret"),
                            tr("smooth_caret_hint"),
                            smooth_caret_control,
                            cx,
                        )
                        .into_any_element(),
                        Self::row(
                            tr("auto_space"),
                            tr("auto_space_hint"),
                            auto_space_control,
                            cx,
                        )
                        .into_any_element(),
                        Self::row(
                            tr("smart_delete"),
                            tr("smart_delete_hint"),
                            smart_delete_control,
                            cx,
                        )
                        .into_any_element(),
                        Self::row(
                            tr("quick_insert"),
                            tr("quick_insert_hint"),
                            quick_insert_control,
                            cx,
                        )
                        .into_any_element(),
                    ];
                    if quick_insert.enabled {
                        rows.push(
                            Self::row(
                                tr("quick_insert_date_format"),
                                tr("quick_insert_date_format_hint"),
                                quick_insert_date_control,
                                cx,
                            )
                            .into_any_element(),
                        );
                        rows.push(
                            Self::row(
                                tr("quick_insert_time_format"),
                                tr("quick_insert_time_format_hint"),
                                quick_insert_time_control,
                                cx,
                            )
                            .into_any_element(),
                        );
                    }
                    rows.push(
                        Self::row(
                            tr("typewriter_mode"),
                            tr("typewriter_mode_hint"),
                            typewriter_mode_control,
                            cx,
                        )
                        .into_any_element(),
                    );
                    if typewriter_mode {
                        rows.push(
                            Self::row(
                                tr("typewriter_dim"),
                                tr("typewriter_dim_hint"),
                                typewriter_dim_control,
                                cx,
                            )
                            .into_any_element(),
                        );
                        if typewriter_dim.enabled {
                            rows.push(
                                Self::row(
                                    tr("typewriter_dim_opacity"),
                                    tr("typewriter_dim_opacity_hint"),
                                    typewriter_dim_opacity_control,
                                    cx,
                                )
                                .into_any_element(),
                            );
                            rows.push(
                                Self::row(
                                    tr("typewriter_dim_shade"),
                                    tr("typewriter_dim_shade_hint"),
                                    typewriter_dim_shade_control,
                                    cx,
                                )
                                .into_any_element(),
                            );
                            rows.push(
                                Self::row(
                                    tr("typewriter_dim_divider"),
                                    tr("typewriter_dim_divider_hint"),
                                    typewriter_dim_divider_control,
                                    cx,
                                )
                                .into_any_element(),
                            );
                        }
                    }
                    rows.extend([
                        Self::row(
                            tr("outline_scroll"),
                            tr("outline_scroll_hint"),
                            outline_scroll_control,
                            cx,
                        )
                        .into_any_element(),
                        Self::block_anim_row(cx).into_any_element(),
                    ]);
                    rows.extend(Self::weather_rows(cx));
                    rows.extend([
                        Self::row(
                            tr("scroll_speed"),
                            tr("scroll_speed_hint"),
                            speed_control,
                            cx,
                        )
                        .into_any_element(),
                        Self::row(
                            tr("typing_sound"),
                            tr("typing_sound_hint"),
                            typing_sound_switch,
                            cx,
                        )
                        .into_any_element(),
                    ]);
                    if typing_sound.enabled {
                        rows.push(
                            Self::row(
                                tr("typing_sound_profile"),
                                tr("typing_sound_profile_hint"),
                                typing_sound_profile_control,
                                cx,
                            )
                            .into_any_element(),
                        );
                        rows.push(
                            Self::row(
                                tr("typing_sound_volume"),
                                tr("typing_sound_volume_hint"),
                                typing_sound_volume_control,
                                cx,
                            )
                            .into_any_element(),
                        );
                    }
                    rows
                },
                cx,
            ));
        content
    }

    /// The weather rows of the Editor tab: what falls, the wind, and two comfort switches.
    fn weather_rows(cx: &App) -> Vec<gpui::AnyElement> {
        use diana_core::weather::{Precip, Wind};
        let t = cx.theme();
        let cfg = crate::weather::settings(cx);

        let precip_buttons =
            div()
                .flex()
                .flex_wrap()
                .gap_1()
                .children(Precip::ALL.into_iter().map(|p| {
                    Button::new(format!("weather-precip-{}", p.id()))
                        .ghost()
                        .xsmall()
                        .label(tr(match p {
                            Precip::None => "weather_none",
                            Precip::Rain => "weather_rain",
                            Precip::Storm => "weather_storm",
                            Precip::Snow => "weather_snow",
                            Precip::Petal => "weather_petal",
                            Precip::Leaf => "weather_leaf",
                        }))
                        .selected(cfg.precip == p)
                        .on_click(move |_, _, cx| set_weather_precip(p, cx))
                }));
        let wind_buttons = Self::segmented_box(cx).children(Wind::ALL.into_iter().map(|w| {
            Button::new(format!("weather-wind-{}", w.id()))
                .ghost()
                .xsmall()
                .label(tr(match w {
                    Wind::None => "weather_wind_none",
                    Wind::Breeze => "weather_wind_breeze",
                    Wind::Gust => "weather_wind_gust",
                }))
                .selected(cfg.wind == w)
                .on_click(move |_, _, cx| set_weather_wind(w, cx))
        }));
        let avoid = Switch::new("weather-avoid-text")
            .checked(cfg.avoid_text)
            .accessibility_label(tr("weather_avoid_text"))
            .on_click(|checked, _, cx| set_weather_avoid_text(*checked, cx));
        let lightning = Switch::new("weather-lightning")
            .checked(cfg.lightning)
            .accessibility_label(tr("weather_lightning"))
            .on_click(|checked, _, cx| set_weather_lightning(*checked, cx));

        let precip_row = v_flex()
            .gap_2p5()
            .py_3p5()
            .child(
                v_flex()
                    .gap_0p5()
                    .child(div().text_sm().font_medium().child(tr("weather")))
                    .child(
                        div()
                            .text_xs()
                            .text_color(t.muted_foreground)
                            .child(tr("weather_hint")),
                    ),
            )
            .child(precip_buttons)
            .into_any_element();

        let mut rows = vec![
            precip_row,
            Self::row(
                tr("weather_wind"),
                tr("weather_wind_hint"),
                wind_buttons,
                cx,
            )
            .into_any_element(),
        ];
        if cfg.precip != Precip::None {
            rows.push(
                Self::row(
                    tr("weather_avoid_text"),
                    tr("weather_avoid_text_hint"),
                    avoid,
                    cx,
                )
                .into_any_element(),
            );
        }
        if cfg.precip == Precip::Storm {
            rows.push(
                Self::row(
                    tr("weather_lightning"),
                    tr("weather_lightning_hint"),
                    lightning,
                    cx,
                )
                .into_any_element(),
            );
        }
        rows
    }

    fn block_anim_row(cx: &App) -> impl IntoElement {
        let t = cx.theme();
        let active = cx
            .try_global::<BlockAnim>()
            .map_or_else(BlockAnimStyle::default, |b| b.0);

        let buttons =
            div()
                .flex()
                .flex_wrap()
                .gap_1()
                .children(BlockAnimStyle::ALL.iter().copied().map(|style| {
                    let label = tr(match style {
                        BlockAnimStyle::Off => "block_anim_off",
                        BlockAnimStyle::Clip => "block_anim_clip",
                        BlockAnimStyle::Spring => "block_anim_spring",
                        BlockAnimStyle::Wipe => "block_anim_wipe",
                        BlockAnimStyle::Stagger => "block_anim_stagger",
                        BlockAnimStyle::Pulse => "block_anim_pulse",
                    });
                    Button::new(format!("block-anim-{}", style.id()))
                        .ghost()
                        .xsmall()
                        .label(label)
                        .selected(active == style)
                        .on_click(move |_, _, cx| set_block_anim(style, cx))
                }));

        v_flex()
            .gap_2p5()
            .py_3p5()
            .child(
                v_flex()
                    .gap_0p5()
                    .child(div().text_sm().font_medium().child(tr("block_anim")))
                    .child(
                        div()
                            .text_xs()
                            .text_color(t.muted_foreground)
                            .child(tr("block_anim_hint")),
                    ),
            )
            .child(buttons)
    }
}
