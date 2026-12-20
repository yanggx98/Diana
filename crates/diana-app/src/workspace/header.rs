use super::*;

impl Workspace {
    /// The title bar of the note pane: the sidebar and mode buttons around the note's name.
    /// `peek` is the copy shown over the note in minimal mode, where the left button leaves
    /// minimal mode instead of hiding the sidebar.
    pub(super) fn render_header(
        &self,
        peek: bool,
        left_pad: f32,
        words: Option<usize>,
        cx: &Context<Self>,
    ) -> gpui::AnyElement {
        let title = self
            .session
            .selected()
            .map_or_else(|| "Diana".to_owned(), |n| n.title.clone());
        let title_icon = self
            .session
            .selected()
            .and_then(|n| self.note_icons.get(&n.path))
            .cloned();
        let subtitle = self.subtitle();
        let is_board = self.session.is_board();
        let view = self.view;
        let t = cx.theme();

        let view_seq = self.animation.view_seq;
        let seg_w = px(58.0);
        let seg_h = px(22.0);
        let seg_pad = px(2.0);
        let seg_gap = px(2.0);
        let (fg, hover_bg, pill_bg, pill_radius) =
            (t.foreground, t.secondary, t.secondary_active, t.radius);
        let to_x = match view {
            ViewMode::Source => seg_pad,
            ViewMode::Live => seg_pad + seg_w + seg_gap,
        };
        let from_x = match view {
            ViewMode::Source => seg_pad + seg_w + seg_gap,
            ViewMode::Live => seg_pad,
        };
        let pill = div()
            .absolute()
            .top(seg_pad)
            .left(to_x)
            .w(seg_w)
            .h(seg_h)
            .rounded(pill_radius)
            .bg(pill_bg);
        let pill = if view_seq > 0 {
            pill.with_animation(
                ("view-mode-pill", view_seq),
                Animation::new(Duration::from_millis(160)).with_easing(ease_in_out),
                move |el, delta| el.left(from_x + (to_x - from_x) * delta),
            )
            .into_any_element()
        } else {
            pill.into_any_element()
        };
        let mode_button =
            |id: &'static str, label: &'static str, icon: IconName, mode: ViewMode| {
                let active = view == mode;
                h_flex()
                    .id(id)
                    .relative()
                    .w(seg_w)
                    .h(seg_h)
                    .items_center()
                    .justify_center()
                    .rounded(pill_radius)
                    .cursor_pointer()
                    .text_xs()
                    .text_color(fg)
                    .when(!active, |el| el.hover(move |d| d.bg(hover_bg)))
                    .child(icon_with_label(icon, label))
                    .on_click(cx.listener(move |this, _, _, cx| this.set_view(mode, cx)))
            };
        // the button of minimal mode: in the peek it leaves it again
        let left = if peek {
            icon_button("toggle-minimal", IconName::Minimize2).tooltip(tr("leave_minimal"))
        } else {
            icon_button("toggle-minimal", IconName::Focus).tooltip(tr("minimal_mode"))
        }
        .on_click(cx.listener(|this, _, window, cx| this.toggle_minimal(window, cx)));

        let bar =
            h_flex()
                .flex_1()
                .min_w(px(0.0))
                .gap_1()
                .pr_3()
                .items_center()
                .child(div().occlude().child(left))
                .child(
                    h_flex()
                        .flex_1()
                        .min_w(px(0.0))
                        .h_full()
                        .gap_2()
                        .items_center()
                        .justify_center()
                        .window_control_area(WindowControlArea::Drag)
                        .when_some(words, |d, n| {
                            d.child(
                                div()
                                    .flex_none()
                                    .text_xs()
                                    .text_color(t.muted_foreground)
                                    .child(message(
                                        if n == 1 { "one_word" } else { "word_count" },
                                        &[("count", &n)],
                                    )),
                            )
                        })
                        .when_some(title_icon, |d, emoji| {
                            d.child(emoji_icon(emoji, self.display_scale, cx))
                        })
                        .child(div().text_sm().font_medium().truncate().child(title))
                        .child(
                            div()
                                .text_xs()
                                .text_color(t.muted_foreground)
                                .truncate()
                                .child(subtitle),
                        ),
                )
                .when(!is_board, |d| {
                    d.child(
                        h_flex()
                            .relative()
                            .occlude()
                            .p(seg_pad)
                            .gap(seg_gap)
                            .rounded(t.radius)
                            .border_1()
                            .border_color(t.border)
                            .child(pill)
                            .child(mode_button(
                                "view-source",
                                tr("source_view"),
                                IconName::Code,
                                ViewMode::Source,
                            ))
                            .child(mode_button(
                                "view-live",
                                tr("live_view"),
                                IconName::Eye,
                                ViewMode::Live,
                            )),
                    )
                })
                .when(!is_board && crate::sound::settings(cx).enabled, |d| {
                    let muted = crate::sound::settings(cx).muted;
                    let sound_icon = if muted {
                        IconName::VolumeX
                    } else {
                        IconName::Volume2
                    };
                    let tip = if muted {
                        tr("typing_sound_unmute")
                    } else {
                        tr("typing_sound_mute")
                    };
                    d.child(
                        div().occlude().child(
                            icon_button("toggle-typing-sound-mute", sound_icon)
                                .tooltip(tip)
                                .selected(!muted)
                                .on_click(|_, _, cx| {
                                    crate::sound::toggle_muted(cx);
                                }),
                        ),
                    )
                })
                .when(!is_board, |d| {
                    d.child(
                        div().occlude().child(
                            icon_button("insert-drawing", IconName::PenTool)
                                .tooltip(tr("canvas_insert_drawing"))
                                .selected(self.overlays.canvas.is_some())
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.open_new_canvas(window, cx);
                                })),
                        ),
                    )
                    .child(
                        div().occlude().child(
                            icon_button("find-in-note", IconName::Search)
                                .tooltip(tr("find_in_note"))
                                .selected(self.find_bar.is_some())
                                .on_click(cx.listener(|this, _, window, cx| {
                                    if this.find_bar.is_some() {
                                        this.close_find(window, cx);
                                    } else {
                                        this.open_find(window, cx);
                                    }
                                })),
                        ),
                    )
                })
                .child(
                    div().occlude().child(
                        icon_button("toggle-graph", IconName::Link)
                            .tooltip(tr("graph_title"))
                            .selected(self.overlays.graph.is_some())
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.toggle_graph(window, cx);
                            })),
                    ),
                )
                .when(!is_board, |d| {
                    d.child(
                        div().occlude().child(
                            icon_button("toggle-outline", IconName::List)
                                .tooltip(tr("outline"))
                                .selected(self.animation.outline.target_on())
                                .on_click(cx.listener(|this, _, window, cx| {
                                    let next = !this.animation.outline.target_on();
                                    this.animation.outline.set_target(next);
                                    this.kick_animation(window, cx);
                                })),
                        ),
                    )
                })
                .when(!peek, |d| {
                    d.child(
                        div().occlude().child(
                            icon_button("toggle-git", IconName::GitBranch)
                                .tooltip("Git")
                                .selected(self.git_open)
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.toggle_git_panel(window, cx)
                                })),
                        ),
                    )
                });

        let header = h_flex()
            .h(px(HEADER_HEIGHT))
            .flex_none()
            .pl(px(left_pad))
            .bg(t.background)
            .when(!peek, |d| d.border_b_1().border_color(t.border))
            .items_center()
            .child(bar);
        if cfg!(target_os = "macos") {
            header.into_any_element()
        } else if peek {
            header.pr(px(108.0)).into_any_element()
        } else if self.git_toggled {
            let closing = !self.git_open;
            header
                .with_animation(
                    ("note-bar-pad", usize::from(closing)),
                    Animation::new(SIDEBAR_SLIDE).with_easing(ease_in_out),
                    move |h, delta| {
                        let open = if closing { 1.0 - delta } else { delta };
                        let pad = (108.0 - crate::git_panel::WIDTH * open).max(0.0);
                        h.pr(px(pad))
                    },
                )
                .into_any_element()
        } else {
            header
                .pr(px(if self.git_open { 0.0 } else { 108.0 }))
                .into_any_element()
        }
    }

    /// Floating update notice at the bottom left when a newer release is available.
    pub(super) fn render_update_notice(&self, cx: &Context<Self>) -> Option<gpui::AnyElement> {
        let release = crate::update::pending(cx)?;
        let t = cx.theme();
        Some(
            div()
                .id("update-notice")
                .absolute()
                .bottom_2()
                .left_3()
                .cursor_pointer()
                .px_1p5()
                .py_0p5()
                .rounded(t.radius)
                .bg(t.background.opacity(0.85))
                .text_xs()
                .text_color(t.primary)
                .hover(|d| d.underline())
                .child(message(
                    "release_available",
                    &[("version", &release.version)],
                ))
                .on_click(|_, _, cx| crate::settings::open(cx))
                .with_animation(
                    "update-notice-pop",
                    Animation::new(crate::popover::POP_DURATION)
                        .with_easing(crate::popover::ease_out_cubic),
                    |el, delta| el.bottom(px(8.0 - 6.0 * (1.0 - delta))).opacity(delta),
                )
                .into_any_element(),
        )
    }

    /// The note's emoji and name, large: shown above the text in minimal mode, where the title
    /// bar that normally carries them is hidden.
    pub(super) fn render_title_block(&self, cx: &Context<Self>) -> gpui::AnyElement {
        let Some(note) = self.session.selected() else {
            return div().into_any_element();
        };
        let icon = self.note_icons.get(&note.path).cloned();
        let left_inset = if self.view == ViewMode::Live {
            crate::editor::BlockMetrics::HANDLE_WIDTH
        } else {
            0.0
        };
        v_flex()
            .h(px(TITLE_BLOCK_HEIGHT))
            .flex_none()
            .pl(px(left_inset))
            .child(
                h_flex()
                    .h(px(48.0))
                    .items_center()
                    .gap_3()
                    .when_some(icon, |d, emoji| {
                        d.child(emoji_icon_sized(emoji, 30.0, self.display_scale, cx))
                    })
                    .child(
                        div()
                            .min_w(px(0.0))
                            .text_size(px(30.0))
                            .font_bold()
                            .truncate()
                            .child(note.title.clone()),
                    ),
            )
            .into_any_element()
    }
}
