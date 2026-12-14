use super::*;

/// A picture (or gallery of pictures) of the note shown large over the window. It takes the focus,
/// so Escape, arrow keys and zoom shortcuts work directly.
pub(super) struct Lightbox {
    images: Vec<Enlarged>,
    index: usize,
    /// Target zoom factor relative to fit-to-window size (`1.0` = fit).
    zoom: f32,
    /// Smoothed zoom factor actually painted.
    zoom_visual: f32,
    /// Target pan offset in logical pixels relative to center.
    pan: (f32, f32),
    /// Smoothed pan offset actually painted (locked 1:1 to `pan` while dragging).
    pan_visual: (f32, f32),
    /// Bumped on prev/next image switch so the slide+fade transition replays.
    switch_seq: usize,
    /// Direction of the last switch (`+1.0` = next, `-1.0` = prev).
    switch_dir: f32,
    /// Active drag state: `(mouse_start, pan_start)`.
    drag: Option<(Point<Pixels>, (f32, f32))>,
    pub(super) focus: FocusHandle,
}

impl Lightbox {
    const MIN_ZOOM: f32 = 0.25;
    const MAX_ZOOM: f32 = 5.0;

    pub(super) fn current(&self) -> &Enlarged {
        &self.images[self.index]
    }

    fn reset_view(&mut self) {
        self.zoom = 1.0;
        self.pan = (0.0, 0.0);
        self.drag = None;
    }

    pub(super) fn step(&mut self, delta: isize) {
        let len = self.images.len();
        if len <= 1 {
            return;
        }
        self.index = (self.index as isize + delta).rem_euclid(len as isize) as usize;
        self.reset_view();
        self.zoom_visual = 1.0;
        self.pan_visual = (0.0, 0.0);
        self.switch_seq = self.switch_seq.wrapping_add(1);
        self.switch_dir = if delta >= 0 { 1.0 } else { -1.0 };
    }

    fn zoom_by(&mut self, factor: f32) {
        let next = (self.zoom * factor).clamp(Self::MIN_ZOOM, Self::MAX_ZOOM);
        self.zoom = next;
        if next <= 1.0 {
            self.pan = (0.0, 0.0);
        }
    }

    /// Advances smooth zoom and pan interpolation. Returns whether motion is still active.
    pub(super) fn advance(&mut self, dt: f32) -> bool {
        let factor = 1.0 - (-20.0 * dt).exp();
        let mut moving = false;
        let dz = self.zoom - self.zoom_visual;
        if dz.abs() < 0.002 {
            self.zoom_visual = self.zoom;
        } else {
            self.zoom_visual += dz * factor;
            moving = true;
        }
        if self.drag.is_some() {
            self.pan_visual = self.pan;
        } else {
            let dx = self.pan.0 - self.pan_visual.0;
            let dy = self.pan.1 - self.pan_visual.1;
            if dx.abs() < 0.25 && dy.abs() < 0.25 {
                self.pan_visual = self.pan;
            } else {
                self.pan_visual.0 += dx * factor;
                self.pan_visual.1 += dy * factor;
                moving = true;
            }
        }
        moving
    }
}

impl Workspace {
    /// A picture was clicked in the open note: it is shown large over the window, with all loaded
    /// pictures of the note available for previous/next navigation.
    pub(super) fn on_image_click(&mut self, cx: &mut Context<Self>) {
        let Some(editor) = self.session.editor().cloned() else {
            return;
        };
        if let Some(image) = editor.update(cx, |e, _| e.take_enlarged()) {
            let gallery = editor.read(cx).enlarged_gallery();
            let (images, index) = match gallery
                .iter()
                .position(|item| std::sync::Arc::ptr_eq(&item.data, &image.data))
            {
                Some(idx) => (gallery, idx),
                None => (vec![image], 0),
            };
            self.overlays.lightbox = Some(Lightbox {
                images,
                index,
                zoom: 1.0,
                zoom_visual: 1.0,
                pan: (0.0, 0.0),
                pan_visual: (0.0, 0.0),
                switch_seq: 0,
                switch_dir: 1.0,
                drag: None,
                focus: cx.focus_handle(),
            });
            self.overlays.pending_lightbox_focus = true;
            cx.notify();
        }
    }

    fn close_lightbox(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.overlays.lightbox.take().is_some() {
            self.focus_editor_or_root(window, cx);
            cx.notify();
        }
    }

    /// The picture, as large as fits in the window (scalable via wheel/buttons, pannable by
    /// dragging, and navigable across all pictures in the note), over a dimmed backdrop.
    pub(super) fn render_lightbox(
        &self,
        window: &Window,
        cx: &Context<Self>,
    ) -> Option<impl IntoElement> {
        let lightbox = self.overlays.lightbox.as_ref()?;
        let current = lightbox.current();
        let view = window.viewport_size();
        let (w, h) = current.size;
        let room = (f32::from(view.width) * 0.90, f32::from(view.height) * 0.80);
        let fit_scale = if w > 0.0 && h > 0.0 {
            (room.0 / w).min(room.1 / h).min(1.0)
        } else {
            1.0
        };
        let scale = fit_scale * lightbox.zoom_visual;
        let alt = current.alt.clone();
        let total = lightbox.images.len();
        let idx = lightbox.index;
        let zoom_pct = (lightbox.zoom * 100.0).round() as i32;
        let (pan_x, pan_y) = lightbox.pan_visual;
        let dragging = lightbox.drag.is_some();
        let switch_seq = lightbox.switch_seq;
        let switch_dir = lightbox.switch_dir;
        let t = cx.theme();

        let content = img(current.data.clone())
            .w(px(w * scale))
            .h(px(h * scale))
            .rounded(px(6.0));
        let inner = if current.surface {
            div()
                .p_4()
                .rounded(px(8.0))
                .bg(t.background)
                .border_1()
                .border_color(t.border)
                .child(content)
                .into_any_element()
        } else {
            content.into_any_element()
        };
        let inner = if switch_seq > 0 {
            div()
                .relative()
                .child(inner)
                .with_animation(
                    ("lightbox-switch", switch_seq),
                    Animation::new(Duration::from_millis(160))
                        .with_easing(crate::popover::ease_out_cubic),
                    move |el, delta| {
                        el.left(px(18.0 * switch_dir * (1.0 - delta)))
                            .opacity(0.35 + 0.65 * delta)
                    },
                )
                .into_any_element()
        } else {
            inner
        };
        let frame = div()
            .id("lightbox-image-frame")
            .relative()
            .left(px(pan_x))
            .top(px(pan_y))
            .when(dragging, |d| d.cursor_grabbing())
            .when(!dragging, |d| d.cursor_grab())
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, e: &MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    let mut animate = false;
                    if let Some(lb) = &mut this.overlays.lightbox {
                        if e.click_count >= 2 {
                            lb.reset_view();
                            animate = true;
                        } else {
                            lb.pan = lb.pan_visual;
                            lb.drag = Some((e.position, lb.pan));
                        }
                        cx.notify();
                    }
                    if animate {
                        this.kick_animation(window, cx);
                    }
                }),
            )
            .child(inner);

        let nav_btn = |id: &'static str, icon: IconName, delta: isize| {
            div()
                .id(id)
                .flex()
                .items_center()
                .justify_center()
                .size(px(40.0))
                .rounded_full()
                .bg(gpui::black().opacity(0.45))
                .text_color(gpui::white().opacity(0.9))
                .cursor_pointer()
                .hover(|d| d.bg(gpui::black().opacity(0.7)))
                .child(Icon::new(icon).size_5())
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    if let Some(lb) = &mut this.overlays.lightbox {
                        lb.step(delta);
                        cx.notify();
                    }
                }))
        };

        let controls = h_flex()
            .id("lightbox-controls")
            .items_center()
            .gap_1()
            .px_2p5()
            .py_1()
            .rounded_full()
            .bg(gpui::black().opacity(0.62))
            .border_1()
            .border_color(gpui::white().opacity(0.14))
            .text_color(gpui::white().opacity(0.9))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                Button::new("lightbox-zoom-out")
                    .ghost()
                    .xsmall()
                    .icon(IconName::Minus)
                    .text_color(gpui::white().opacity(0.9))
                    .on_click(cx.listener(|this, _, window, cx| {
                        if let Some(lb) = &mut this.overlays.lightbox {
                            lb.zoom_by(1.0 / 1.25);
                            this.kick_animation(window, cx);
                        }
                    })),
            )
            .child(
                Button::new("lightbox-zoom-reset")
                    .ghost()
                    .xsmall()
                    .label(format!("{zoom_pct}%"))
                    .text_color(gpui::white().opacity(0.9))
                    .on_click(cx.listener(|this, _, window, cx| {
                        if let Some(lb) = &mut this.overlays.lightbox {
                            lb.reset_view();
                            this.kick_animation(window, cx);
                        }
                    })),
            )
            .child(
                Button::new("lightbox-zoom-in")
                    .ghost()
                    .xsmall()
                    .icon(IconName::Plus)
                    .text_color(gpui::white().opacity(0.9))
                    .on_click(cx.listener(|this, _, window, cx| {
                        if let Some(lb) = &mut this.overlays.lightbox {
                            lb.zoom_by(1.25);
                            this.kick_animation(window, cx);
                        }
                    })),
            )
            .when(total > 1, |d| {
                d.child(
                    div()
                        .mx_1()
                        .h(px(12.0))
                        .w(px(1.0))
                        .bg(gpui::white().opacity(0.22)),
                )
                .child(
                    div()
                        .px_1()
                        .text_xs()
                        .text_color(gpui::white().opacity(0.8))
                        .child(format!("{} / {total}", idx + 1)),
                )
            });

        Some(crate::popover::backdrop_fade_in(
            div()
                .id("lightbox")
                .absolute()
                .inset_0()
                .overflow_hidden()
                .occlude()
                .track_focus(&lightbox.focus)
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .on_key_down(cx.listener(|this, e: &gpui::KeyDownEvent, window, cx| {
                    match e.keystroke.key.as_str() {
                        "escape" => this.close_lightbox(window, cx),
                        "left" => {
                            if let Some(lb) = &mut this.overlays.lightbox {
                                lb.step(-1);
                                cx.notify();
                            }
                        }
                        "right" => {
                            if let Some(lb) = &mut this.overlays.lightbox {
                                lb.step(1);
                                cx.notify();
                            }
                        }
                        "+" | "=" => {
                            if let Some(lb) = &mut this.overlays.lightbox {
                                lb.zoom_by(1.25);
                                this.kick_animation(window, cx);
                            }
                        }
                        "-" => {
                            if let Some(lb) = &mut this.overlays.lightbox {
                                lb.zoom_by(1.0 / 1.25);
                                this.kick_animation(window, cx);
                            }
                        }
                        "0" => {
                            if let Some(lb) = &mut this.overlays.lightbox {
                                lb.reset_view();
                                this.kick_animation(window, cx);
                            }
                        }
                        _ => {}
                    }
                }))
                .on_scroll(cx.listener(|this, e: &gpui::ScrollEvent, window, cx| {
                    cx.stop_propagation();
                    let dy = match e.delta {
                        gpui::ScrollDelta::Lines(p) => p.y,
                        gpui::ScrollDelta::Pixels(p) => f32::from(p.y) / 40.0,
                    };
                    if dy.abs() > f32::EPSILON
                        && let Some(lb) = &mut this.overlays.lightbox
                    {
                        let factor = if dy > 0.0 { 1.12 } else { 1.0 / 1.12 };
                        lb.zoom_by(factor);
                        this.kick_animation(window, cx);
                    }
                }))
                .on_mouse_move(cx.listener(|this, e: &gpui::MouseMoveEvent, _, cx| {
                    if let Some(lb) = &mut this.overlays.lightbox
                        && let Some((start, origin)) = lb.drag
                    {
                        let dx = f32::from(e.position.x - start.x);
                        let dy = f32::from(e.position.y - start.y);
                        let next = (origin.0 + dx, origin.1 + dy);
                        lb.pan = next;
                        lb.pan_visual = next;
                        cx.notify();
                    }
                }))
                .on_mouse_up(
                    MouseButton::Left,
                    cx.listener(|this, _, _, cx| {
                        if let Some(lb) = &mut this.overlays.lightbox
                            && lb.drag.take().is_some()
                        {
                            cx.notify();
                        }
                    }),
                )
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, window, cx| this.close_lightbox(window, cx)),
                )
                .child(crate::popover::pop_in_offset(
                    div().child(frame),
                    "lightbox-frame-pop",
                    8.0,
                    crate::popover::DIALOG_DURATION,
                ))
                .when(total > 1, |d| {
                    d.child(
                        div()
                            .absolute()
                            .left(px(20.0))
                            .top_0()
                            .bottom_0()
                            .flex()
                            .items_center()
                            .child(nav_btn("lightbox-prev", IconName::ChevronLeft, -1)),
                    )
                    .child(
                        div()
                            .absolute()
                            .right(px(20.0))
                            .top_0()
                            .bottom_0()
                            .flex()
                            .items_center()
                            .child(nav_btn("lightbox-next", IconName::ChevronRight, 1)),
                    )
                })
                .child(
                    v_flex()
                        .absolute()
                        .bottom(px(20.0))
                        .left_0()
                        .right_0()
                        .items_center()
                        .gap_2()
                        .when(!alt.is_empty(), |d| {
                            d.child(
                                div()
                                    .max_w(px(640.0))
                                    .truncate()
                                    .text_sm()
                                    .text_color(gpui::white().opacity(0.85))
                                    .child(alt),
                            )
                        })
                        .child(controls),
                ),
            "lightbox-backdrop-fade",
            0.84,
        ))
    }
}
