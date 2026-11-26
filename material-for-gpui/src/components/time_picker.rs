//! Material 3 time picker (12-hour dial): pick the hour on the dial, then the minute.
//!
//! ```ignore
//! let picker = cx.new(|cx| TimePicker::new(cx).time(14, 30));
//! cx.subscribe(&picker, |_, _, ev: &TimePickerEvent, _| { ... }).detach();
//! ```

use std::f32::consts::PI;

use gpui::{
    Bounds, Context, DispatchPhase, ElementId, EventEmitter, IntoElement, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, PathBuilder, Pixels, Render, SharedString,
    Window, canvas, div, point, prelude::*, px,
};

use crate::interaction::{focusable, pointer_used};
use crate::ripple::ripple;
use crate::theme::{ActiveTheme, TypographyExt, elevation, shape, type_scale};

const DIAL: f32 = 256.0;
const RADIUS: f32 = 101.0; // distance of the number ring from the center
const HANDLE: f32 = 48.0;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Mode {
    Hour,
    Minute,
}

#[derive(Clone, Copy, Debug)]
pub enum TimePickerEvent {
    /// `hour` is 0–23.
    Change { hour: u32, minute: u32 },
}

/// Angle in degrees clockwise from 12 o'clock, in `0.0..360.0`, of the offset `(dx, dy)`
/// from the dial center (screen coordinates: `y` grows downwards).
pub fn dial_angle(dx: f32, dy: f32) -> f32 {
    dx.atan2(-dy).to_degrees().rem_euclid(360.0)
}

/// Hour 1–12 for a dial angle (30° per hour).
pub fn hour_from_angle(angle: f32) -> u32 {
    match ((angle / 30.0).round() as i32).rem_euclid(12) {
        0 => 12,
        h => h as u32,
    }
}

/// Minute 0–59 for a dial angle (6° per minute).
pub fn minute_from_angle(angle: f32) -> u32 {
    ((angle / 6.0).round() as i32).rem_euclid(60) as u32
}

/// 24-hour value for a 12-hour clock reading (`12 AM` is 0, `12 PM` is 12).
pub fn to_24h(hour12: u32, pm: bool) -> u32 {
    (hour12 % 12) + if pm { 12 } else { 0 }
}

/// 12-hour reading `(hour 1–12, is_pm)` for a 24-hour value.
pub fn to_12h(hour24: u32) -> (u32, bool) {
    let h = hour24 % 24;
    (if h % 12 == 0 { 12 } else { h % 12 }, h >= 12)
}

pub struct TimePicker {
    hour12: u32,
    minute: u32,
    pm: bool,
    mode: Mode,
    dragging: bool,
    dial: Bounds<Pixels>,
}

impl EventEmitter<TimePickerEvent> for TimePicker {}

impl TimePicker {
    /// Starts at 12:00 AM, ready to pick the hour.
    pub fn new(_cx: &mut Context<Self>) -> Self {
        Self {
            hour12: 12,
            minute: 0,
            pm: false,
            mode: Mode::Hour,
            dragging: false,
            dial: Bounds::default(),
        }
    }

    /// Sets the time (`hour` 0–23).
    pub fn time(mut self, hour: u32, minute: u32) -> Self {
        let (h, pm) = to_12h(hour);
        self.hour12 = h;
        self.pm = pm;
        self.minute = minute.min(59);
        self
    }

    pub fn hour(&self) -> u32 {
        to_24h(self.hour12, self.pm)
    }
    pub fn minute(&self) -> u32 {
        self.minute
    }

    fn emit(&self, cx: &mut Context<Self>) {
        cx.emit(TimePickerEvent::Change {
            hour: self.hour(),
            minute: self.minute,
        });
        cx.notify();
    }

    fn set_from_position(&mut self, position: gpui::Point<Pixels>, cx: &mut Context<Self>) {
        let center = self.dial.center();
        let angle = dial_angle(
            f32::from(position.x - center.x),
            f32::from(position.y - center.y),
        );
        match self.mode {
            Mode::Hour => self.hour12 = hour_from_angle(angle),
            Mode::Minute => self.minute = minute_from_angle(angle),
        }
        self.emit(cx);
    }
}

impl Render for TimePicker {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let c = cx.theme().colors.clone();
        let key = cx.entity_id().as_u64();
        let entity = cx.entity();

        // ---- header: HH : MM and AM / PM --------------------------------------------------
        let time_box = |label: String, mode: Mode, window: &mut Window, cx: &mut Context<Self>| {
            let active = self.mode == mode;
            let (bg, fg) = if active {
                (c.primary_container, c.on_primary_container)
            } else {
                (c.surface_container_highest, c.on_surface)
            };
            let id = ElementId::Name(format!("tp-{mode:?}-{key}").into());
            let el = ripple(
                div().id(id.clone()),
                &id,
                fg.opacity(0.12),
                shape::SMALL,
                window,
                cx,
            )
            .flex()
            .items_center()
            .justify_center()
            .w(px(96.0))
            .h(px(80.0))
            .rounded(shape::SMALL)
            .bg(bg)
            .text_color(fg)
            .type_style(type_scale::DISPLAY_LARGE)
            .cursor_pointer()
            .child(SharedString::from(label))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.mode = mode;
                cx.notify();
            }));
            focusable(el, vec![], cx)
        };

        let period =
            |label: &'static str, pm: bool, window: &mut Window, cx: &mut Context<Self>| {
                let active = self.pm == pm;
                let (bg, fg) = if active {
                    (c.tertiary_container, c.on_tertiary_container)
                } else {
                    (gpui::transparent_black(), c.on_surface_variant)
                };
                let id = ElementId::Name(format!("tp-{label}-{key}").into());
                let el = ripple(
                    div().id(id.clone()),
                    &id,
                    fg.opacity(0.12),
                    px(0.0),
                    window,
                    cx,
                )
                .flex()
                .items_center()
                .justify_center()
                .h(px(40.0))
                .w_full()
                .bg(bg)
                .text_color(fg)
                .type_style(type_scale::TITLE_MEDIUM)
                .cursor_pointer()
                .child(label)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.pm = pm;
                    this.emit(cx);
                }));
                focusable(el, vec![], cx)
            };

        let hour_box = time_box(format!("{:02}", self.hour12), Mode::Hour, window, cx);
        let minute_box = time_box(format!("{:02}", self.minute), Mode::Minute, window, cx);
        let am = period("AM", false, window, cx);
        let pm = period("PM", true, window, cx);

        // ---- dial -------------------------------------------------------------------------
        let handle_angle = match self.mode {
            Mode::Hour => self.hour12 as f32 * 30.0,
            Mode::Minute => self.minute as f32 * 6.0,
        };
        let a = handle_angle * PI / 180.0;
        let (hx, hy) = (RADIUS * a.sin(), -RADIUS * a.cos()); // handle offset from the center
        let center = DIAL / 2.0;

        // twelve labels: 1..12 in hour mode, 05..55 + 00 in minute mode
        let labels = (1..=12u32).map(|i| {
            let ang = i as f32 * 30.0 * PI / 180.0;
            let (x, y) = (center + RADIUS * ang.sin(), center - RADIUS * ang.cos());
            let text = match self.mode {
                Mode::Hour => i.to_string(),
                Mode::Minute => format!("{:02}", (i * 5) % 60),
            };
            let under_handle = match self.mode {
                Mode::Hour => i == self.hour12,
                Mode::Minute => (i * 5) % 60 == self.minute,
            };
            div()
                .absolute()
                .left(px(x - HANDLE / 2.0))
                .top(px(y - HANDLE / 2.0))
                .size(px(HANDLE))
                .flex()
                .items_center()
                .justify_center()
                .text_color(if under_handle {
                    c.on_primary
                } else {
                    c.on_surface
                })
                .type_style(type_scale::BODY_LARGE)
                .child(SharedString::from(text))
        });

        let measure = entity.clone();
        let drag = entity.clone();
        let selector_color = c.primary;
        let dial = div()
            .relative()
            .size(px(DIAL))
            .flex_none()
            .rounded(shape::FULL)
            .bg(c.surface_container_highest)
            .cursor_pointer()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, e: &MouseDownEvent, _, cx| {
                    pointer_used(cx);
                    this.dragging = true;
                    this.set_from_position(e.position, cx);
                }),
            )
            // the canvas measures the dial and registers window-level drag handlers
            .child(
                canvas(
                    move |bounds, _, cx| {
                        measure.update(cx, |s, _| s.dial = bounds);
                        bounds
                    },
                    move |_, bounds, window, _| {
                        // selector line from the center to the handle
                        let c0 = bounds.center();
                        let mut line = PathBuilder::stroke(px(2.0));
                        line.move_to(c0);
                        line.line_to(point(c0.x + px(hx), c0.y + px(hy)));
                        if let Ok(path) = line.build() {
                            window.paint_path(path, selector_color);
                        }

                        let moving = drag.clone();
                        window.on_mouse_event(move |ev: &MouseMoveEvent, phase, _, cx| {
                            if phase == DispatchPhase::Bubble {
                                moving.update(cx, |s, cx| {
                                    if s.dragging {
                                        s.set_from_position(ev.position, cx);
                                    }
                                });
                            }
                        });
                        let releasing = drag.clone();
                        window.on_mouse_event(move |_: &MouseUpEvent, _, _, cx| {
                            releasing.update(cx, |s, cx| {
                                if s.dragging {
                                    s.dragging = false;
                                    // after choosing the hour, move on to the minute
                                    if s.mode == Mode::Hour {
                                        s.mode = Mode::Minute;
                                    }
                                    cx.notify();
                                }
                            });
                        });
                    },
                )
                .absolute()
                .top_0()
                .left_0()
                .size_full(),
            )
            // handle circle and center dot sit above the line, below the labels
            .child(
                div()
                    .absolute()
                    .left(px(center + hx - HANDLE / 2.0))
                    .top(px(center + hy - HANDLE / 2.0))
                    .size(px(HANDLE))
                    .rounded(shape::FULL)
                    .bg(c.primary),
            )
            .child(
                div()
                    .absolute()
                    .left(px(center - 4.0))
                    .top(px(center - 4.0))
                    .size(px(8.0))
                    .rounded(shape::FULL)
                    .bg(c.primary),
            )
            .children(labels);

        div()
            .flex()
            .flex_col()
            .items_center()
            .gap(px(24.0))
            .w(px(328.0))
            .p(px(24.0))
            .rounded(shape::EXTRA_LARGE)
            .bg(c.surface_container_high)
            .shadow(elevation(3, c.shadow))
            .text_color(c.on_surface)
            .child(
                div()
                    .w_full()
                    .text_color(c.on_surface_variant)
                    .type_style(type_scale::LABEL_MEDIUM)
                    .child("Select time"),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .child(hour_box)
                    .child(div().type_style(type_scale::DISPLAY_LARGE).child(":"))
                    .child(minute_box)
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_none()
                            .w(px(52.0))
                            .rounded(shape::SMALL)
                            .border_1()
                            .border_color(c.outline)
                            .child(am)
                            .child(div().w_full().h(px(1.0)).bg(c.outline))
                            .child(pm),
                    ),
            )
            .child(dial)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dial_angles_are_clockwise_from_twelve() {
        assert!((dial_angle(0.0, -10.0) - 0.0).abs() < 1e-3); // straight up
        assert!((dial_angle(10.0, 0.0) - 90.0).abs() < 1e-3); // right = 3 o'clock
        assert!((dial_angle(0.0, 10.0) - 180.0).abs() < 1e-3); // down = 6 o'clock
        assert!((dial_angle(-10.0, 0.0) - 270.0).abs() < 1e-3); // left = 9 o'clock
    }

    #[test]
    fn hours_from_angles() {
        assert_eq!(hour_from_angle(0.0), 12);
        assert_eq!(hour_from_angle(29.0), 1);
        assert_eq!(hour_from_angle(90.0), 3);
        assert_eq!(hour_from_angle(180.0), 6);
        assert_eq!(hour_from_angle(270.0), 9);
        assert_eq!(hour_from_angle(359.0), 12); // wraps back to 12
        assert_eq!(hour_from_angle(344.0), 11);
    }

    #[test]
    fn minutes_from_angles() {
        assert_eq!(minute_from_angle(0.0), 0);
        assert_eq!(minute_from_angle(90.0), 15);
        assert_eq!(minute_from_angle(180.0), 30);
        assert_eq!(minute_from_angle(270.0), 45);
        assert_eq!(minute_from_angle(359.0), 0); // wraps
        assert_eq!(minute_from_angle(355.0), 59); // 354° is exactly minute 59
        assert_eq!(minute_from_angle(357.5), 0); // past the 357° midpoint rounds to 0
    }

    #[test]
    fn every_hour_round_trips_through_its_dial_position() {
        for h in 1..=12u32 {
            let a = h as f32 * 30.0 * PI / 180.0;
            let angle = dial_angle(a.sin(), -a.cos());
            assert_eq!(hour_from_angle(angle), h);
        }
    }

    #[test]
    fn every_minute_round_trips_through_its_dial_position() {
        for m in 0..60u32 {
            let a = m as f32 * 6.0 * PI / 180.0;
            let angle = dial_angle(a.sin(), -a.cos());
            assert_eq!(minute_from_angle(angle), m);
        }
    }

    #[test]
    fn twelve_hour_conversion() {
        assert_eq!(to_24h(12, false), 0); // 12 AM
        assert_eq!(to_24h(12, true), 12); // 12 PM
        assert_eq!(to_24h(1, false), 1);
        assert_eq!(to_24h(11, true), 23);
        assert_eq!(to_12h(0), (12, false));
        assert_eq!(to_12h(12), (12, true));
        assert_eq!(to_12h(13), (1, true));
        assert_eq!(to_12h(23), (11, true));
        for h in 0..24 {
            let (h12, pm) = to_12h(h);
            assert_eq!(to_24h(h12, pm), h);
        }
    }
}
