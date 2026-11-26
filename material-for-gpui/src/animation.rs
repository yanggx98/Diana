//! Time-based transitions for stateless (`RenderOnce`) components.
//!
//! GPUI only animates through `with_animation` (a looping/one-shot animation driven by a
//! closure), which doesn't fit "animate when this prop changes". Instead we keep a tiny
//! per-element state (via `Window::use_keyed_state`): when the target value changes the
//! transition restarts from the *current* value, so interrupting an animation midway is
//! smooth. While a transition runs we ask for the next animation frame.
//!
//! Exit animations are not supported: a component that is no longer rendered is gone
//! immediately, so only enter transitions and prop-change transitions exist.

use std::time::{Duration, Instant};

use gpui::{App, ElementId, Hsla, Rgba, Window};

/// Standard Material durations.
pub(crate) mod duration {
    use std::time::Duration;
    pub const SHORT: Duration = Duration::from_millis(150);
    pub const MEDIUM: Duration = Duration::from_millis(250);
    pub const LONG: Duration = Duration::from_millis(350);
}

struct Transition {
    from: f32,
    to: f32,
    start: Instant,
}

/// Material "emphasized decelerate" easing: cubic-bezier(0.05, 0.7, 0.1, 1).
/// Fast start, long gentle settle — used for most enter/state transitions.
pub(crate) fn ease(t: f32) -> f32 {
    cubic_bezier(0.05, 0.7, 0.1, 1.0, t.clamp(0.0, 1.0))
}

/// Evaluates a CSS-style cubic bezier easing curve at time `x` by bisection.
fn cubic_bezier(x1: f32, y1: f32, x2: f32, y2: f32, x: f32) -> f32 {
    let bez = |a: f32, b: f32, t: f32| {
        let u = 1.0 - t;
        3.0 * u * u * t * a + 3.0 * u * t * t * b + t * t * t
    };
    let (mut lo, mut hi) = (0.0f32, 1.0f32);
    for _ in 0..24 {
        let mid = (lo + hi) / 2.0;
        if bez(x1, x2, mid) < x {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    bez(y1, y2, (lo + hi) / 2.0)
}

/// Animates a value towards `target` (usually 0.0 / 1.0 for off / on) and returns the
/// current value. The first time `key` is seen the value starts *at* `target`, so nothing
/// animates on mount.
///
/// `key` must be unique per animated element (include the component's id).
pub(crate) fn transition(
    key: impl Into<ElementId>,
    target: f32,
    duration: Duration,
    window: &mut Window,
    cx: &mut App,
) -> f32 {
    transition_from(key, target, target, duration, window, cx)
}

/// Like [`transition`], but a newly seen `key` starts at `initial` and animates to `target`.
/// Used for enter animations (`initial = 0.0`, `target = 1.0`).
pub(crate) fn transition_from(
    key: impl Into<ElementId>,
    initial: f32,
    target: f32,
    duration: Duration,
    window: &mut Window,
    cx: &mut App,
) -> f32 {
    let state = window.use_keyed_state(key, cx, |_, _| Transition {
        from: initial,
        to: target,
        start: Instant::now(),
    });
    let (from, to, start) = {
        let s = state.read(cx);
        (s.from, s.to, s.start)
    };

    let t = (start.elapsed().as_secs_f32() / duration.as_secs_f32()).min(1.0);
    let current = from + (to - from) * ease(t);

    if (target - to).abs() > f32::EPSILON {
        // Retarget: continue from wherever we are right now.
        state.update(cx, |s, _| {
            s.from = current;
            s.to = target;
            s.start = Instant::now();
        });
        window.request_animation_frame();
    } else if t < 1.0 {
        window.request_animation_frame();
    }
    current
}

pub(crate) fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

/// Interpolates colors in premultiplied RGB, so fading from/to a transparent color doesn't
/// pass through a muddy intermediate (and avoids HSL hue wrap-around).
pub(crate) fn lerp_color(a: Hsla, b: Hsla, t: f32) -> Hsla {
    let (a, b): (Rgba, Rgba) = (a.into(), b.into());
    let alpha = lerp(a.a, b.a, t);
    if alpha <= f32::EPSILON {
        return Rgba {
            r: b.r,
            g: b.g,
            b: b.b,
            a: 0.0,
        }
        .into();
    }
    let mix = |x: f32, y: f32| lerp(x * a.a, y * b.a, t) / alpha;
    Rgba {
        r: mix(a.r, b.r),
        g: mix(a.g, b.g),
        b: mix(a.b, b.b),
        a: alpha,
    }
    .into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn easing_is_monotonic_with_fixed_endpoints() {
        assert!(ease(0.0).abs() < 1e-3);
        assert!((ease(1.0) - 1.0).abs() < 1e-3);
        let mut prev = 0.0;
        for i in 1..=100 {
            let v = ease(i as f32 / 100.0);
            assert!(v >= prev - 1e-4, "not monotonic at {i}: {v} < {prev}");
            prev = v;
        }
    }

    #[test]
    fn easing_decelerates() {
        // "decelerate": most of the motion happens early
        assert!(ease(0.25) > 0.5);
    }

    #[test]
    fn lerp_endpoints() {
        assert_eq!(lerp(2.0, 10.0, 0.0), 2.0);
        assert_eq!(lerp(2.0, 10.0, 1.0), 10.0);
        assert_eq!(lerp(2.0, 10.0, 0.5), 6.0);
    }

    #[test]
    fn color_lerp_keeps_rgb_when_fading_from_transparent() {
        let red: Hsla = Rgba {
            r: 1.0,
            g: 0.0,
            b: 0.0,
            a: 1.0,
        }
        .into();
        let clear: Hsla = Rgba {
            r: 0.0,
            g: 0.0,
            b: 0.0,
            a: 0.0,
        }
        .into();
        let half: Rgba = lerp_color(clear, red, 0.5).into();
        // half-transparent *red*, not dark red
        assert!((half.a - 0.5).abs() < 1e-3);
        assert!(
            (half.r - 1.0).abs() < 1e-2 && half.g < 1e-2 && half.b < 1e-2,
            "{half:?}"
        );
    }

    #[test]
    fn color_lerp_endpoints() {
        let a: Hsla = Rgba {
            r: 0.2,
            g: 0.4,
            b: 0.6,
            a: 1.0,
        }
        .into();
        let b: Hsla = Rgba {
            r: 0.9,
            g: 0.1,
            b: 0.3,
            a: 1.0,
        }
        .into();
        let start: Rgba = lerp_color(a, b, 0.0).into();
        let end: Rgba = lerp_color(a, b, 1.0).into();
        assert!((start.r - 0.2).abs() < 1e-2 && (end.r - 0.9).abs() < 1e-2);
    }
}
