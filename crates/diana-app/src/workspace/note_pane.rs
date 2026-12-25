use super::outline::OutlineView;
use super::*;

impl Workspace {
    /// The note's name is not shown above its text when its first line is a heading with the
    /// same words.
    fn title_duplicates(&self, cx: &App) -> bool {
        let Some((note, editor)) = self.session.loaded() else {
            return false;
        };
        duplicates_title(editor.read(cx).doc().text(), &note.title)
    }

    /// Height of the title block at this point of the transition.
    pub(super) fn title_block_height(&self, cx: &App) -> f32 {
        if self.session.selected().is_some() && !self.title_duplicates(cx) {
            TITLE_BLOCK_HEIGHT * self.animation.minimal.eased()
        } else {
            0.0
        }
    }

    /// The space above the note's text inside the scroll container: its top padding and the title
    /// block.
    pub(super) fn lead_height(&self, cx: &App) -> f32 {
        note_top_padding(self.animation.minimal.eased()) + self.title_block_height(cx)
    }

    /// Distance from the top of the window to the top of the note's text (ignoring scroll): the
    /// visible part of the header chrome plus the padding and title block inside the scroll area.
    pub(super) fn note_top_in_window(&self, cx: &App) -> f32 {
        HEADER_HEIGHT * (1.0 - self.animation.minimal.eased()) + self.lead_height(cx)
    }

    // ---- the note pane -----------------------------------------------------------------

    pub(super) fn render_note_pane(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let (heads, words) = self.outline_and_words(cx);
        let heading_lines: Vec<usize> = heads.iter().map(|h| h.line).collect();
        let spy = self
            .session
            .editor()
            .map(|e| e.read(cx).outline_scroll_state(&heading_lines))
            .unwrap_or_default();
        let caret_scrolling = self
            .session
            .editor()
            .is_some_and(|e| e.read(cx).is_caret_scrolling());
        let active_heading = if heads.is_empty() {
            0
        } else {
            self.animation
                .resolve_outline_heading(
                    spy.active,
                    self.session.scroll.offset().y,
                    caret_scrolling,
                )
                .min(heads.len() - 1)
        };
        if !heads.is_empty() {
            self.animation.auto_scroll_outline(active_heading);
        }
        let indicator_y = if heads.is_empty() {
            0.0
        } else {
            let target_y = active_heading as f32 * OUTLINE_ROW_HEIGHT;
            let current = self.animation.target_indicator(target_y);
            if (current - target_y).abs() > 0.25 {
                self.schedule_animation(window, cx);
            }
            current
        };
        // how far into minimal mode the transition is: 0 normal, 1 minimal
        let m = self.animation.minimal.eased();
        let rest = 1.0 - m;
        let top_pad = note_top_padding(m);
        let has_links = !self.indexes.backlinks().is_empty() || !self.outgoing_links().is_empty();
        let outline_col = (!heads.is_empty() || has_links).then(|| {
            self.render_outline(
                &heads,
                OutlineView {
                    active: active_heading,
                    visible: spy.visible,
                    indicator_y,
                    expand: self.animation.outline.eased(),
                    top: top_pad,
                },
                cx,
            )
        });
        let show_title = m > 0.0 && self.session.selected().is_some() && !self.title_duplicates(cx);
        // the front matter was read with the outline just above; Source mode shows it as text
        let front = self.visible_properties();
        let wheel = cx.entity();
        let pointer = cx.entity();
        let t = cx.theme();

        let bottom_pad = if self.session.selected().is_some() {
            let scroll_h = self.session.scroll.bounds().size.height;
            let vh = if scroll_h > px(1.0) {
                scroll_h
            } else {
                window.viewport_size().height
            };
            let typewriter = cx
                .try_global::<crate::editor::TypewriterMode>()
                .is_some_and(|t| t.0);
            crate::editor::bottom_overscroll(vh, typewriter)
        } else {
            px(48.0)
        };

        let body = div()
            .id("note-scroll")
            .track_scroll(&self.session.scroll)
            // pictures can be dropped anywhere on the note, not just on its text
            .on_drop(cx.listener(|this, files: &ExternalPaths, window, cx| {
                this.on_files_dropped(files, window, cx)
            }))
            .flex_1()
            .min_w(px(0.0))
            .overflow_y_scroll()
            .px(px(28.0))
            .pt(px(top_pad))
            .pb(bottom_pad)
            .child(
                div()
                    .w_full()
                    .when_some(crate::settings::editor_width(cx).max_width_px(), |d, w| {
                        d.max_w(px(w))
                    })
                    .mx_auto()
                    .when(show_title, |d| {
                        d.child(
                            div()
                                .flex_none()
                                .overflow_hidden()
                                .h(px(TITLE_BLOCK_HEIGHT * m))
                                .opacity(m)
                                .child(self.render_title_block(cx)),
                        )
                    })
                    .when_some(self.status.clone(), |d, status| {
                        d.child(div().mb_3().text_sm().text_color(t.danger).child(status))
                    })
                    .when(self.session.selected().is_none(), |d| {
                        d.child(
                            div()
                                .text_color(t.muted_foreground)
                                .child(tr("select_note")),
                        )
                    })
                    .when_some(front.clone(), |d, front| {
                        d.child(self.render_properties(&front, cx))
                    })
                    .when_some(self.session.editor().cloned(), |d, editor| {
                        let lh = crate::settings::line_height(cx);
                        let body_size = crate::settings::font_size(cx);
                        let source_size = (body_size - 2.0).max(11.0);
                        let body_font = crate::settings::editor_body_font(cx);
                        let code_font = crate::settings::editor_code_font(cx);
                        let has_front = front.is_some();
                        let note_anim_id = ("note-fade", editor.entity_id().as_u64());
                        d.child(
                            div()
                                .when(has_front, |d| d.mt_3())
                                .text_color(t.foreground)
                                .map(|d| match self.view {
                                    ViewMode::Source => d
                                        .font(code_font)
                                        .text_size(px(source_size))
                                        .line_height(px((source_size * lh).round())),
                                    ViewMode::Live => d
                                        .when_some(body_font, |d, font| d.font(font))
                                        .text_size(px(body_size))
                                        .line_height(px((body_size * lh).round())),
                                })
                                .child(editor)
                                .with_animation(
                                    note_anim_id,
                                    Animation::new(Duration::from_millis(90))
                                        .with_easing(crate::popover::ease_out_cubic),
                                    |el, delta| el.opacity(delta),
                                ),
                        )
                    }),
            );

        // the title bar, folded away as minimal mode comes in
        let fullscreen = window.is_fullscreen();
        let chrome = (m < 1.0).then(|| {
            let left_pad =
                top_bar_left_pad(cfg!(target_os = "macos"), fullscreen, SIDEBAR_WIDTH * rest);
            v_flex()
                .flex_none()
                .overflow_hidden()
                .h(px(HEADER_HEIGHT * rest))
                .opacity(rest)
                .child(self.render_header(false, left_pad, words, cx))
        });
        // the peek: the title bar and toolbar over the note, from the top edge (it is shown and
        // hidden by `on_pointer_move`, from where the mouse is, not from hover: a hover is lost
        // over the draggable title and over buttons, and the peek would flicker)
        let minimal_on = self.animation.minimal.target_on() && m >= 1.0;
        let shown = self.animation.peek.eased();
        let peek = (minimal_on && shown > 0.0).then(|| {
            let left_pad = top_bar_left_pad(cfg!(target_os = "macos"), fullscreen, 0.0);
            div()
                .id("peek")
                .occlude()
                .absolute()
                .top(px(-PEEK_HEIGHT * (1.0 - shown)))
                .left_0()
                .right_0()
                .h(px(PEEK_HEIGHT))
                .opacity(shown)
                .bg(t.background)
                .border_b_1()
                .border_color(t.border)
                .child(self.render_header(true, left_pad, words, cx))
        });

        let scroll_shadow_handle = self.session.scroll.clone();
        let dark_theme = t.is_dark();
        let scroll_shadow = (rest > 0.0).then(|| {
            canvas(
                |bounds, _, _| bounds,
                move |bounds, _, window, _| {
                    let scrolled =
                        (-f32::from(scroll_shadow_handle.offset().y)).clamp(0.0, 20.0) / 20.0;
                    if scrolled <= 0.0 {
                        return;
                    }
                    let alpha = scrolled * rest * if dark_theme { 0.34 } else { 0.09 };
                    window.with_content_mask(Some(gpui::ContentMask { bounds }), |window| {
                        let bar = gpui::Bounds::new(
                            gpui::point(bounds.origin.x, bounds.origin.y - px(2.0)),
                            gpui::size(bounds.size.width, px(2.0)),
                        );
                        window.paint_drop_shadows(
                            bar,
                            gpui::Corners::default(),
                            &[gpui::BoxShadow {
                                color: gpui::hsla(0.0, 0.0, 0.0, alpha),
                                offset: gpui::point(Pixels::ZERO, px(2.0)),
                                blur_radius: px(8.0),
                                spread_radius: Pixels::ZERO,
                                inset: false,
                            }],
                        );
                    });
                },
            )
            .absolute()
            .top_0()
            .left_0()
            .right_0()
            .h(px(12.0))
        });

        let bg = t.background;
        if let Some(board) = self.session.board().cloned() {
            let drop_accent = t.primary;
            return v_flex()
                .relative()
                .flex_1()
                .min_w(px(0.0))
                .h_full()
                .bg(bg)
                .children(chrome)
                .child(
                    div()
                        .id("board-pane")
                        .relative()
                        .flex_1()
                        .min_w(px(0.0))
                        .min_h(px(0.0))
                        .can_drop(|dragged, _, _| {
                            dragged
                                .downcast_ref::<DraggedTreeItem>()
                                .is_some_and(DraggedTreeItem::has_droppable_board_notes)
                        })
                        .drag_over::<DraggedTreeItem>(move |style, item, _, _| {
                            if item.has_droppable_board_notes() {
                                style.border_2().border_color(drop_accent)
                            } else {
                                style
                            }
                        })
                        .on_drop(cx.listener(|this, item: &DraggedTreeItem, window, cx| {
                            let notes = item.droppable_board_notes();
                            if !notes.is_empty() {
                                this.drop_notes_on_board(notes, window.mouse_position(), cx);
                            }
                        }))
                        .child(board)
                        .when_some(self.status.clone(), |d, status| {
                            d.child(
                                div()
                                    .absolute()
                                    .bottom(px(14.0))
                                    .right(px(14.0))
                                    .px_3()
                                    .py_1()
                                    .rounded(px(8.0))
                                    .bg(t.popover)
                                    .border_1()
                                    .border_color(t.danger)
                                    .text_xs()
                                    .text_color(t.danger)
                                    .child(status),
                            )
                        }),
                )
                .children(peek)
                .child(
                    canvas(
                        |bounds, _, _| bounds,
                        move |_, _, window, _| {
                            window.on_mouse_event(
                                move |event: &MouseMoveEvent, phase, window, cx| {
                                    if phase == DispatchPhase::Bubble {
                                        pointer.update(cx, |this, cx| {
                                            this.on_pointer_move(event.position.y, window, cx)
                                        });
                                    }
                                },
                            );
                        },
                    )
                    .absolute()
                    .size_full(),
                )
                .into_any_element();
        }

        if let Some(folder_view) = self.session.folder_view().cloned() {
            let (popover_bg, danger_fg) = (t.popover, t.danger);
            folder_view.update(cx, |v, _| v.set_top_pad(top_pad));
            return v_flex()
                .relative()
                .flex_1()
                .min_w(px(0.0))
                .h_full()
                .bg(bg)
                .children(chrome)
                .child(
                    div()
                        .id("folder-pane")
                        .relative()
                        .flex_1()
                        .min_w(px(0.0))
                        .min_h(px(0.0))
                        .flex()
                        .flex_col()
                        .child(folder_view)
                        .when_some(self.status.clone(), |d, status| {
                            d.child(
                                div()
                                    .absolute()
                                    .bottom(px(14.0))
                                    .right(px(14.0))
                                    .px_3()
                                    .py_1()
                                    .rounded(px(8.0))
                                    .bg(popover_bg)
                                    .border_1()
                                    .border_color(danger_fg)
                                    .text_xs()
                                    .text_color(danger_fg)
                                    .child(status),
                            )
                        }),
                )
                .children(peek)
                .child(
                    canvas(
                        |bounds, _, _| bounds,
                        move |_, _, window, _| {
                            window.on_mouse_event(
                                move |event: &MouseMoveEvent, phase, window, cx| {
                                    if phase == DispatchPhase::Bubble {
                                        pointer.update(cx, |this, cx| {
                                            this.on_pointer_move(event.position.y, window, cx)
                                        });
                                    }
                                },
                            );
                        },
                    )
                    .absolute()
                    .size_full(),
                )
                .into_any_element();
        }

        let pet_cfg = crate::pet::settings(cx);
        let show_pet = pet_cfg.enabled && !pet_cfg.species.is_empty();
        let (perches, scroll_y) = if show_pet && pet_cfg.roam_blocks {
            self.session.editor().map_or_else(
                || (Vec::new(), Pixels::ZERO),
                |ed| {
                    let e = ed.read(cx);
                    (e.visible_perches(), e.scroll_offset_y())
                },
            )
        } else {
            (Vec::new(), Pixels::ZERO)
        };
        self.pet.update(cx, |p, cx| {
            p.sync_config(
                show_pet,
                &pet_cfg.species,
                pet_cfg.prop_mode,
                pet_cfg.style,
                pet_cfg.roam_blocks,
                cx,
            );
            p.sync_world(perches, scroll_y, cx);
        });
        let pet_view = show_pet.then(|| self.pet.clone());

        let weather_cfg = crate::weather::settings(cx);
        if weather_cfg.precip != diana_core::weather::Precip::None
            || weather_cfg.wind != diana_core::weather::Wind::None
            || self.weather.read(cx).is_active()
        {
            let (perches, column) = self.session.editor().map_or_else(
                || (Vec::new(), None),
                |ed| {
                    let e = ed.read(cx);
                    (e.visible_perches(), e.text_column())
                },
            );
            let dark = cx.theme().is_dark();
            self.weather
                .update(cx, |w, cx| w.sync(weather_cfg, dark, perches, column, cx));
        } else {
            self.weather
                .update(cx, |w, cx| w.sync(weather_cfg, false, Vec::new(), None, cx));
        }
        let weather_view = self.weather.clone();

        v_flex()
            .relative()
            .flex_1()
            .min_w(px(0.0))
            .h_full()
            .bg(bg)
            .children(chrome)
            .child(
                h_flex()
                    .relative()
                    .flex_1()
                    .min_h(px(0.0))
                    .items_stretch()
                    .child(
                        div()
                            .relative()
                            .flex_1()
                            .min_w(px(0.0))
                            .flex()
                            .flex_col()
                            .child(weather_view)
                            .child(body)
                            .children(scroll_shadow)
                            .children(pet_view)
                            .when_some(self.find_bar.as_ref(), |d, fb| {
                                let base_top = 8.0 + 36.0 * m;
                                d.child(
                                    div()
                                        .absolute()
                                        // below the window buttons in minimal mode
                                        .top(px(base_top))
                                        .right_4()
                                        .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                            cx.stop_propagation()
                                        })
                                        .child(fb.view.clone())
                                        .with_animation(
                                            "find-bar-pop",
                                            Animation::new(crate::popover::POP_DURATION)
                                                .with_easing(crate::popover::ease_out_cubic),
                                            move |el, delta| {
                                                el.top(px(base_top - 8.0 * (1.0 - delta)))
                                                    .opacity(delta)
                                            },
                                        ),
                                )
                            }),
                    )
                    .children(outline_col)
                    // A mouse wheel moves the note in steps; catch those before the scroll area
                    // does and glide instead. Touchpads send pixels and keep the normal path.
                    .child(
                        canvas(
                            |bounds, _, _| bounds,
                            move |bounds, _, window, _| {
                                window.on_mouse_event(
                                    move |event: &ScrollEvent, phase, window, cx| {
                                        // a menu or dialog over the note scrolls on its own
                                        if phase == DispatchPhase::Capture
                                            && bounds.contains(&event.position)
                                            && {
                                                let ws = wheel.read(cx);
                                                !ws.overlays.is_covering()
                                                    && ws.overlays.slash_menu.is_none()
                                            }
                                        {
                                            if event.delta.precise() {
                                                wheel.update(cx, |this, cx| {
                                                    this.animation.clear_outline_lock();
                                                    if let Some(editor) = this.session.editor() {
                                                        editor.read(cx).on_manual_scroll();
                                                    }
                                                    cx.notify();
                                                });
                                            } else {
                                                let dy =
                                                    event.delta.pixel_delta(window.line_height()).y;
                                                cx.stop_propagation();
                                                wheel.update(cx, |this, cx| {
                                                    this.smooth_scroll(dy, window, cx)
                                                });
                                            }
                                        }
                                    },
                                );
                                // where the mouse is decides whether the peek shows (the
                                // pane starts at the top of the window)
                                window.on_mouse_event(
                                    move |event: &MouseMoveEvent, phase, window, cx| {
                                        if phase == DispatchPhase::Bubble {
                                            pointer.update(cx, |this, cx| {
                                                this.on_pointer_move(event.position.y, window, cx)
                                            });
                                        }
                                    },
                                );
                            },
                        )
                        .absolute()
                        .size_full(),
                    ),
            )
            .children(self.render_update_notice(cx))
            .children(peek)
            .into_any_element()
    }
}
