//! Material ripple.
//!
//! The ripple is an overlay layer: an absolutely positioned child painted beneath the
//! element's content. It is a real circle growing from the press point, clipped to the
//! element's own shape (including per-corner radii).
//!
//! GPUI's content mask is rectangular, so `overflow_hidden` can't clip to rounded corners.
//! Instead we clip geometrically: the circle and the element's rounded rectangle are both
//! turned into polygons (the rounded rectangle is convex), intersected with
//! Sutherland–Hodgman, and the result is filled as a path.

use std::f32::consts::{FRAC_PI_2, PI, TAU};
use std::time::{Duration, Instant};

use crate::animation::ease;
use crate::theme::state;

use gpui::{
    App, Bounds, Corners, Div, ElementId, Entity, Hsla, MouseButton, PathBuilder, Pixels, Point,
    Stateful, Window, canvas, point, prelude::*, px,
};

const EXPAND: Duration = Duration::from_millis(350);
const FADE: Duration = Duration::from_millis(250);
const CIRCLE_SEGMENTS: usize = 72;
const CORNER_SEGMENTS: usize = 12;

const HOVER_FADE: Duration = Duration::from_millis(150);

struct RippleState {
    origin: Point<Pixels>,
    pressed: Option<Instant>,
    released: Option<Instant>,
    // hover state layer: fades between `hover_from` and `hover_to` since `hover_since`
    hover_from: f32,
    hover_to: f32,
    hover_since: Instant,
}

impl Default for RippleState {
    fn default() -> Self {
        Self {
            origin: Point::default(),
            pressed: None,
            released: None,
            hover_from: 0.0,
            hover_to: 0.0,
            hover_since: Instant::now(),
        }
    }
}

impl RippleState {
    /// Current hover strength in 0..=1, and whether it is still moving.
    fn hover_value(&self) -> (f32, bool) {
        let t = (self.hover_since.elapsed().as_secs_f32() / HOVER_FADE.as_secs_f32()).min(1.0);
        (
            self.hover_from + (self.hover_to - self.hover_from) * ease(t),
            t < 1.0,
        )
    }

    fn set_hover(&mut self, hovered: bool) {
        let target = if hovered { 1.0 } else { 0.0 };
        if (self.hover_to - target).abs() > f32::EPSILON {
            self.hover_from = self.hover_value().0;
            self.hover_to = target;
            self.hover_since = Instant::now();
        }
    }
}

/// Adds a ripple to a stateful div. Call it right after `div().id(..)` — before adding
/// children — so the ripple paints beneath the content.
///
/// `color` should already include the ripple opacity (≈ 12% of the content color) and
/// `radius` is the element's corner radius (a single `Pixels`, or per-corner `Corners`).
pub(crate) fn ripple(
    el: Stateful<Div>,
    id: &ElementId,
    color: Hsla,
    radius: impl Into<Corners<Pixels>>,
    window: &mut Window,
    cx: &mut App,
) -> Stateful<Div> {
    let radius: Corners<Pixels> = radius.into();
    let state = window.use_keyed_state((id.clone(), "ripple"), cx, |_, _| RippleState::default());

    let down = state.clone();
    let up = state.clone();
    let up_out = state.clone();
    let hover = state.clone();

    el.on_hover(move |hovered, window, cx| {
        hover.update(cx, |s, _| s.set_hover(*hovered));
        window.refresh();
    })
    .on_mouse_down(MouseButton::Left, move |e, window, cx| {
        down.update(cx, |s, _| {
            s.origin = e.position;
            s.pressed = Some(Instant::now());
            s.released = None;
        });
        window.refresh();
    })
    .on_mouse_up(MouseButton::Left, move |_, window, cx| {
        release(&up, window, cx)
    })
    .on_mouse_up_out(MouseButton::Left, move |_, window, cx| {
        release(&up_out, window, cx)
    })
    .child(
        canvas(
            |bounds, _, _| bounds,
            move |_, bounds, window, cx| paint(&state, bounds, color, radius, window, cx),
        )
        // Without explicit insets an absolute child sits at its *static position*, i.e.
        // after the parent's padding, which shifted the ripple on padded elements.
        .absolute()
        .top_0()
        .left_0()
        .size_full(),
    )
}

/// Whether the pointer is down on the element with this id right now (pressed, not yet released).
/// Components use it to morph their shape while pressed; the press itself re-renders the window.
pub(crate) fn is_pressed(id: &ElementId, window: &mut Window, cx: &mut App) -> bool {
    let state = window.use_keyed_state((id.clone(), "ripple"), cx, |_, _| RippleState::default());
    let s = state.read(cx);
    s.pressed.is_some() && s.released.is_none()
}

fn release(state: &Entity<RippleState>, window: &mut Window, cx: &mut App) {
    state.update(cx, |s, _| {
        if s.pressed.is_some() && s.released.is_none() {
            s.released = Some(Instant::now());
        }
    });
    window.refresh();
}

fn paint(
    state: &Entity<RippleState>,
    bounds: Bounds<Pixels>,
    color: Hsla,
    radius: Corners<Pixels>,
    window: &mut Window,
    cx: &mut App,
) {
    let (left, top) = (f32::from(bounds.left()), f32::from(bounds.top()));
    let (right, bottom) = (f32::from(bounds.right()), f32::from(bounds.bottom()));
    let shape = rounded_rect_polygon(left, top, right, bottom, radius);

    // Hover state layer: the element's own shape, filled at 8% and faded in / out.
    let ((hover, hover_moving), origin, pressed, released) = {
        let s = state.read(cx);
        (s.hover_value(), s.origin, s.pressed, s.released)
    };
    if hover > 0.001 {
        let mut builder = PathBuilder::fill();
        builder.add_polygon(&to_points(&shape), true);
        if let Ok(path) = builder.build() {
            // `color` is the 12% ripple color; scale it down to the 8% hover layer
            window.paint_path(
                path,
                color.opacity(hover * state::HOVER / state::PRESSED_RIPPLE),
            );
        }
    }
    if hover_moving {
        window.request_animation_frame();
    }

    let Some(pressed) = pressed else { return };

    let now = Instant::now();
    let t = (now.saturating_duration_since(pressed).as_secs_f32() / EXPAND.as_secs_f32()).min(1.0);
    let eased = 1.0 - (1.0 - t).powi(3);

    // Fade starts on release, but never before the expansion has finished.
    let fade_start = released.map(|r| r.max(pressed + EXPAND));
    let fade = fade_start
        .map(|f| now.saturating_duration_since(f).as_secs_f32() / FADE.as_secs_f32())
        .unwrap_or(0.0);
    if fade >= 1.0 {
        // only clear the ripple itself; the hover layer keeps its own state
        state.update(cx, |s, _| {
            s.pressed = None;
            s.released = None;
        });
        return;
    }

    let (ox, oy) = (
        f32::from(origin.x).clamp(left, right),
        f32::from(origin.y).clamp(top, bottom),
    );

    // The circle must reach the farthest corner to cover the whole element at t = 1.
    let reach = (ox - left)
        .max(right - ox)
        .hypot((oy - top).max(bottom - oy));
    let circle = circle_polygon(ox, oy, reach * eased);
    let clipped = clip_convex(circle, &shape);

    if clipped.len() >= 3 {
        let mut builder = PathBuilder::fill();
        builder.add_polygon(&to_points(&clipped), true);
        if let Ok(path) = builder.build() {
            // `color` already carries the ripple opacity; `opacity` multiplies on top of it
            window.paint_path(path, color.opacity(1.0 - fade));
        }
    }

    if t < 1.0 || released.is_some() {
        window.request_animation_frame();
    }
}

type P = (f32, f32);

fn to_points(poly: &[P]) -> Vec<Point<Pixels>> {
    poly.iter().map(|&(x, y)| point(px(x), px(y))).collect()
}

fn circle_polygon(cx: f32, cy: f32, r: f32) -> Vec<P> {
    (0..CIRCLE_SEGMENTS)
        .map(|i| {
            let a = TAU * i as f32 / CIRCLE_SEGMENTS as f32;
            (cx + r * a.cos(), cy + r * a.sin())
        })
        .collect()
}

/// Clockwise (on screen) polygon of a rounded rectangle with per-corner radii.
fn rounded_rect_polygon(l: f32, t: f32, r: f32, b: f32, radii: Corners<Pixels>) -> Vec<P> {
    let max = ((r - l) / 2.0).min((b - t) / 2.0).max(0.0);
    let fit = |p: Pixels| f32::from(p).clamp(0.0, max);
    let (tl, tr, br, bl) = (
        fit(radii.top_left),
        fit(radii.top_right),
        fit(radii.bottom_right),
        fit(radii.bottom_left),
    );

    let mut pts = Vec::with_capacity(4 * (CORNER_SEGMENTS + 1));
    let mut arc = |cx: f32, cy: f32, radius: f32, start: f32| {
        if radius < 0.01 {
            pts.push((cx, cy));
            return;
        }
        for i in 0..=CORNER_SEGMENTS {
            let a = start + FRAC_PI_2 * i as f32 / CORNER_SEGMENTS as f32;
            pts.push((cx + radius * a.cos(), cy + radius * a.sin()));
        }
    };
    arc(l + tl, t + tl, tl, PI); // top-left:  left edge -> top edge
    arc(r - tr, t + tr, tr, PI + FRAC_PI_2); // top-right
    arc(r - br, b - br, br, 0.0); // bottom-right
    arc(l + bl, b - bl, bl, FRAC_PI_2); // bottom-left
    pts
}

fn cross(a: P, b: P, p: P) -> f32 {
    (b.0 - a.0) * (p.1 - a.1) - (b.1 - a.1) * (p.0 - a.0)
}

/// Sutherland–Hodgman: clip `subject` by a convex, clockwise-on-screen polygon.
fn clip_convex(subject: Vec<P>, clip: &[P]) -> Vec<P> {
    let mut out = subject;
    for i in 0..clip.len() {
        let (a, b) = (clip[i], clip[(i + 1) % clip.len()]);
        if (b.0 - a.0).abs() < 1e-4 && (b.1 - a.1).abs() < 1e-4 {
            continue; // zero-length edge (zero-radius corner joins)
        }
        let input = std::mem::take(&mut out);
        if input.is_empty() {
            break;
        }
        for j in 0..input.len() {
            let cur = input[j];
            let prev = input[(j + input.len() - 1) % input.len()];
            let (cur_in, prev_in) = (cross(a, b, cur) >= 0.0, cross(a, b, prev) >= 0.0);
            if cur_in != prev_in {
                let (d1, d2) = (cross(a, b, prev), cross(a, b, cur));
                let k = d1 / (d1 - d2);
                out.push((prev.0 + k * (cur.0 - prev.0), prev.1 + k * (cur.1 - prev.1)));
            }
            if cur_in {
                out.push(cur);
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn area(poly: &[P]) -> f32 {
        let mut s = 0.0;
        for i in 0..poly.len() {
            let (a, b) = (poly[i], poly[(i + 1) % poly.len()]);
            s += a.0 * b.1 - b.0 * a.1;
        }
        s.abs() / 2.0
    }

    fn pill() -> Vec<P> {
        rounded_rect_polygon(0.0, 0.0, 100.0, 40.0, Corners::all(px(20.0)))
    }

    #[test]
    fn huge_circle_fills_exactly_the_element_shape() {
        let clipped = clip_convex(circle_polygon(50.0, 20.0, 500.0), &pill());
        let expected = 100.0 * 40.0 - (4.0 - PI) * 20.0 * 20.0; // pill area
        assert!(
            (area(&clipped) - expected).abs() < 5.0,
            "{} vs {expected}",
            area(&clipped)
        );
    }

    #[test]
    fn small_circle_inside_is_unchanged() {
        let clipped = clip_convex(circle_polygon(50.0, 20.0, 10.0), &pill());
        let expected = PI * 10.0 * 10.0;
        assert!(
            (area(&clipped) - expected).abs() < 3.0,
            "{} vs {expected}",
            area(&clipped)
        );
    }

    #[test]
    fn circle_in_the_cut_off_corner_is_empty() {
        // (1, 1) lies outside a pill's rounded corner
        let clipped = clip_convex(circle_polygon(1.0, 1.0, 2.0), &pill());
        assert!(clipped.len() < 3 || area(&clipped) < 0.01);
    }

    #[test]
    fn square_corners_are_kept_when_radius_is_zero() {
        let rect = rounded_rect_polygon(0.0, 0.0, 100.0, 40.0, Corners::all(px(0.0)));
        let clipped = clip_convex(circle_polygon(50.0, 20.0, 500.0), &rect);
        assert!((area(&clipped) - 4000.0).abs() < 1.0, "{}", area(&clipped));
    }

    #[test]
    fn per_corner_radii_only_round_the_requested_side() {
        // last segment of a segmented button: round on the right, square on the left
        let radii = Corners {
            top_left: px(0.0),
            bottom_left: px(0.0),
            top_right: px(20.0),
            bottom_right: px(20.0),
        };
        let shape = rounded_rect_polygon(0.0, 0.0, 100.0, 40.0, radii);
        let clipped = clip_convex(circle_polygon(50.0, 20.0, 500.0), &shape);
        let expected = 100.0 * 40.0 - 2.0 * (1.0 - PI / 4.0) * 20.0 * 20.0;
        assert!(
            (area(&clipped) - expected).abs() < 5.0,
            "{} vs {expected}",
            area(&clipped)
        );
        // left corners must be present as real corners
        assert!(clipped.iter().any(|&(x, y)| x < 0.5 && y < 0.5));
        assert!(clipped.iter().any(|&(x, y)| x < 0.5 && y > 39.5));
    }
}
