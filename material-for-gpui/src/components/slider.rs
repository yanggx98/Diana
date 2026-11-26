use gpui::{
    Bounds, Context, CursorStyle, DispatchPhase, EventEmitter, FocusHandle, IntoElement,
    KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Render,
    Window, canvas, div, prelude::*, px, relative,
};

use crate::interaction::{pointer_used, show_focus_ring};

use crate::theme::{ActiveTheme, shape, state};

#[derive(Clone, Copy, Debug)]
pub enum SliderEvent {
    Change(f32),
}

/// Material 3 continuous / discrete slider. An entity: create with `cx.new(|_| Slider::new())`
/// and subscribe to [`SliderEvent::Change`]; read with `slider.read(cx).value()`.
pub struct Slider {
    value: f32,
    min: f32,
    max: f32,
    step: Option<f32>,
    disabled: bool,
    dragging: bool,
    bounds: Bounds<Pixels>,
    focus: Option<FocusHandle>,
}

impl EventEmitter<SliderEvent> for Slider {}

impl Default for Slider {
    fn default() -> Self {
        Self::new()
    }
}

impl Slider {
    pub fn new() -> Self {
        Self {
            value: 0.0,
            min: 0.0,
            max: 1.0,
            step: None,
            disabled: false,
            dragging: false,
            bounds: Bounds::default(),
            focus: None,
        }
    }

    pub fn range(mut self, min: f32, max: f32) -> Self {
        self.min = min;
        self.max = max.max(min + f32::EPSILON);
        self.value = self.value.clamp(self.min, self.max);
        self
    }
    pub fn step(mut self, step: f32) -> Self {
        self.step = Some(step);
        self
    }
    pub fn value(mut self, v: f32) -> Self {
        self.value = v.clamp(self.min, self.max);
        self
    }
    pub fn disabled(mut self, d: bool) -> Self {
        self.disabled = d;
        self
    }

    pub fn get(&self) -> f32 {
        self.value
    }

    pub fn set_value(&mut self, v: f32, cx: &mut Context<Self>) {
        let mut v = v.clamp(self.min, self.max);
        if let Some(step) = self.step.filter(|s| *s > 0.0) {
            v = (self.min + ((v - self.min) / step).round() * step).clamp(self.min, self.max);
        }
        if (v - self.value).abs() > f32::EPSILON {
            self.value = v;
            cx.emit(SliderEvent::Change(v));
        }
        cx.notify();
    }

    fn set_from_x(&mut self, x: Pixels, cx: &mut Context<Self>) {
        let w: f32 = self.bounds.size.width.into();
        if w <= 0.0 {
            return;
        }
        let t = ((x - self.bounds.left()) / self.bounds.size.width).clamp(0.0, 1.0);
        self.set_value(self.min + t * (self.max - self.min), cx);
    }

    fn fraction(&self) -> f32 {
        ((self.value - self.min) / (self.max - self.min)).clamp(0.0, 1.0)
    }
}

impl Render for Slider {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let c = cx.theme().colors.clone();
        let t = self.fraction();
        let dis = self.disabled;
        let entity = cx.entity();
        let focus = self
            .focus
            .get_or_insert_with(|| cx.focus_handle().tab_stop(true))
            .clone();
        let focus_visible = !dis && focus.is_focused(window) && show_focus_ring(cx);

        let (active, inactive, handle) = if dis {
            (
                c.on_surface.opacity(state::DISABLED_CONTENT),
                c.on_surface.opacity(state::DISABLED_CONTAINER),
                c.on_surface.opacity(state::DISABLED_CONTENT),
            )
        } else {
            (c.primary, c.secondary_container, c.primary)
        };

        let measure = entity.clone();
        let track_events = entity.clone();

        let mut root = div()
            .flex()
            .items_center()
            .w_full()
            .h(px(40.0))
            .px(px(10.0))
            .cursor(if dis {
                CursorStyle::OperationNotAllowed
            } else {
                CursorStyle::PointingHand
            });

        if !dis {
            root = root
                .track_focus(&focus)
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, e: &MouseDownEvent, _, cx| {
                        pointer_used(cx);
                        this.dragging = true;
                        this.set_from_x(e.position.x, cx);
                    }),
                )
                .on_key_down(cx.listener(|this, e: &KeyDownEvent, _, cx| {
                    let step = this.step.unwrap_or((this.max - this.min) / 20.0);
                    let target = match e.keystroke.key.as_str() {
                        "left" | "down" => this.value - step,
                        "right" | "up" => this.value + step,
                        "home" => this.min,
                        "end" => this.max,
                        _ => return,
                    };
                    this.set_value(target, cx);
                    cx.stop_propagation();
                }));
        }

        root.child(
            div()
                .relative()
                .w_full()
                .h(px(4.0))
                .rounded(shape::FULL)
                .bg(inactive)
                .child(
                    canvas(
                        move |bounds, _, cx| {
                            measure.update(cx, |s, _| s.bounds = bounds);
                        },
                        move |_, _, window, _| {
                            let e = track_events.clone();
                            window.on_mouse_event(move |ev: &MouseMoveEvent, phase, _, cx| {
                                if phase == DispatchPhase::Bubble {
                                    e.update(cx, |s, cx| {
                                        if s.dragging {
                                            s.set_from_x(ev.position.x, cx);
                                        }
                                    });
                                }
                            });
                            let e = track_events.clone();
                            window.on_mouse_event(move |_: &MouseUpEvent, _, _, cx| {
                                e.update(cx, |s, cx| {
                                    if s.dragging {
                                        s.dragging = false;
                                        cx.notify();
                                    }
                                });
                            });
                        },
                    )
                    .absolute()
                    .size_full(),
                )
                .child(
                    div()
                        .absolute()
                        .top_0()
                        .left_0()
                        .h_full()
                        .w(relative(t))
                        .rounded(shape::FULL)
                        .bg(active),
                )
                .when((self.dragging || focus_visible) && !dis, |d| {
                    d.child(
                        div()
                            .absolute()
                            .top(px(-18.0))
                            .left(relative(t))
                            .ml(px(-20.0))
                            .size(px(40.0))
                            .rounded(shape::FULL)
                            .bg(c.primary.opacity(0.16)),
                    )
                })
                .child(
                    div()
                        .absolute()
                        .top(px(-8.0))
                        .left(relative(t))
                        .ml(px(-10.0))
                        .size(px(20.0))
                        .rounded(shape::FULL)
                        .bg(handle),
                ),
        )
    }
}
